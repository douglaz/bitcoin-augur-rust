#!/usr/bin/env python3
"""test-node-memory.py SERVER: fails when the server makes the memory of its Bitcoin node climb.

Starts a node without peers, fills its mempool with 30,000 transactions, lets the server collect every second for a minute
and compares the memory of the node before with the most it used. Each RPC thread of a node can keep what its largest answer needed, so a
single request shows nothing. Needs bitcoind; `nix develop .#node` has it. Takes about 80 seconds.
"""
import base64
import hashlib
import http.client
import json
import pathlib
import socket
import struct
import subprocess
import sys
import tempfile
import time

TRANSACTIONS, OUTPUTS = 30_000, 2_000
COLLECTIONS = 50
# About 150 when the server asks for new transactions only, and 3,000 when it asks for all details every time
MAX_GROWTH_MB = 500

# Every coin is locked to the script OP_TRUE, so that nothing has to be signed.
SCRIPT = b"\x00\x20" + hashlib.sha256(b"\x51").digest()


def spend(txid, output, values):
    """A transaction with one input, as hex, and its ID."""
    source = b"\x01" + bytes.fromhex(txid)[::-1] + struct.pack("<I", output) + b"\x00" + b"\xff" * 4
    count = bytes([len(values)]) if len(values) < 253 else b"\xfd" + struct.pack("<H", len(values))
    targets = count + b"".join(struct.pack("<qB", value, len(SCRIPT)) + SCRIPT for value in values)
    version, lock_time = struct.pack("<I", 2), bytes(4)
    signed = version + b"\x00\x01" + source + targets + b"\x01\x01\x51" + lock_time
    unsigned = version + source + targets + lock_time
    return signed.hex(), hashlib.sha256(hashlib.sha256(unsigned).digest()).digest()[::-1].hex()


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def until(what, attempt, seconds):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        try:
            if result := attempt():
                return result
        except (OSError, http.client.HTTPException):
            pass
        time.sleep(0.2)
    sys.exit(f"FAILED: {what} not within {seconds} seconds")


def test(server, folder, processes):
    port, cookie = free_port(), folder / "regtest/.cookie"
    node = subprocess.Popen(
        ["bitcoind", "-regtest", f"-datadir={folder}", "-listen=0", "-connect=0", "-dnsseed=0", f"-rpcport={port}"]
        + ["-rpcthreads=64", "-minrelaytxfee=0", "-checkmempool=0", "-printtoconsole=0"]
    )
    processes.append(node)

    def request(calls):
        login = base64.b64encode(cookie.read_bytes()).decode()
        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=60)
        body = json.dumps([{"id": i, "method": m, "params": p} for i, (m, *p) in enumerate(calls)])
        connection.request("POST", "/", body, {"Authorization": f"Basic {login}"})
        return json.loads(connection.getresponse().read())

    def call(*calls):
        answers = request(calls)
        for answer in answers:
            assert answer["error"] is None, answer["error"]
        return [answer["result"] for answer in answers]

    until("the node answers", lambda: request([("getblockcount",)])[0]["error"] is None, 60)
    address = call(("decodescript", "51"))[0]["segwit"]["address"]
    parents = TRANSACTIONS // OUTPUTS
    blocks = call(("generatetoaddress", 100 + parents, address))[0][:parents]
    coins = []
    for block in call(*(("getblock", block, 2) for block in blocks)):
        reward = block["tx"][0]
        value = round(reward["vout"][0]["value"] * 1e8) // OUTPUTS - 100
        raw, txid = spend(reward["txid"], 0, [value] * OUTPUTS)
        call(("sendrawtransaction", raw))
        coins += [(txid, output, value) for output in range(OUTPUTS)]
    while call(("getmempoolinfo",))[0]["size"]:
        call(("generatetoaddress", 1, address))
    for start in range(0, len(coins), 500):
        batch = coins[start : start + 500]
        call(*(("sendrawtransaction", spend(txid, n, [value - 1000])[0]) for txid, n, value in batch))
    assert call(("getmempoolinfo",))[0]["size"] == TRANSACTIONS

    def memory(field):
        status = pathlib.Path(f"/proc/{node.pid}/status").read_text()
        return next(int(line.split()[1]) for line in status.splitlines() if line.startswith(field)) // 1024

    # Forgets the peak of filling the mempool
    pathlib.Path(f"/proc/{node.pid}/clear_refs").write_text("5")
    before, log = memory("VmRSS"), folder / "server.log"
    flags = ["--host=127.0.0.1", f"--port={free_port()}", f"--rpc-url=http://127.0.0.1:{port}", "--interval-secs=1"]
    with log.open("w") as out:
        flags += [f"--rpc-cookie-file={cookie}", f"--data-dir={folder / 'snapshots'}"]
        processes.append(subprocess.Popen([server, *flags], stdout=out, stderr=out))
    fetched = f"Fetched {TRANSACTIONS} mempool transactions"
    until(f"{COLLECTIONS} collections", lambda: log.read_text().count(fetched) >= COLLECTIONS, 120)
    peak = memory("VmHWM")
    print(f"The node used {before} MB before and at most {peak} MB during {COLLECTIONS} collections")
    if peak - before > MAX_GROWTH_MB:
        sys.exit(f"FAILED: that is more than {MAX_GROWTH_MB} MB of growth")


processes = []
with tempfile.TemporaryDirectory() as name:
    try:
        test(sys.argv[1], pathlib.Path(name), processes)
    finally:
        for process in reversed(processes):
            process.kill()
            process.wait()
