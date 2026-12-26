# Container image

`ghcr.io/douglaz/bitcoin-augur-rust` holds the static server binary and an empty data folder, and nothing else: no shell and no
tools. It is for `x86_64` Linux. Each release has three tags: the version such as `0.1.0`, `0.1` for its newest patch, and
`latest`.

- The server runs as user and group 65532.
- `/data` is a volume and the working directory. The snapshots go to `/data/mempool_data`, and a configuration file called
  `/data/augur.yaml` is read if it exists.
- The root file system may be read-only, and the server needs no capabilities.

## With your node

The cookie file of Bitcoin Core can only be read by the user of the node, so give the server a login of its own, for example one
made with `rpcauth.py` of Bitcoin Core. For a node on another machine:

```sh
export AUGUR_BITCOIN_RPC_USERNAME=myuser
export AUGUR_BITCOIN_RPC_PASSWORD=mypass
docker run --detach --name augur --restart unless-stopped \
  --read-only --cap-drop ALL --security-opt no-new-privileges \
  --publish 127.0.0.1:8080:8080 --volume augur-data:/data \
  --env AUGUR_BITCOIN_RPC_USERNAME --env AUGUR_BITCOIN_RPC_PASSWORD \
  --env AUGUR_BITCOIN_RPC_URL=http://192.0.2.10:8332 \
  ghcr.io/douglaz/bitcoin-augur-rust:0.1.0
```

With `http://` anyone between the two machines can read the login. Use a network that you trust, a tunnel or `https://`.

Inside a container `localhost` is the container itself. For a node that only listens on `127.0.0.1` of the same machine, use its
network: put `--network host --env AUGUR_SERVER_HOST=127.0.0.1` in place of `--publish` and `AUGUR_BITCOIN_RPC_URL`.

An `https://` address of a node needs a certificate from a public authority. Others can't be added.

## Compose

```yaml
services:
  augur:
    image: ghcr.io/douglaz/bitcoin-augur-rust:0.1.0
    restart: unless-stopped
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    ports: ["127.0.0.1:8080:8080"]
    volumes: ["augur-data:/data"]
    environment:
      AUGUR_BITCOIN_RPC_URL: http://192.0.2.10:8332
      # Without a value here they come from your environment or from a file called .env.
      AUGUR_BITCOIN_RPC_USERNAME:
      AUGUR_BITCOIN_RPC_PASSWORD:
volumes:
  augur-data:
```

## Health

The image checks itself: `docker ps` shows `healthy` while the fees can be trusted, and `unhealthy` after the node has failed for a
while. The check reads the port from the environment or the file, so set it there and not with `--port`.

## Kubernetes

Kubernetes ignores the check in the image, so name `/health` as the readiness probe. Do not use it as the liveness probe: a node that
fails would restart the server, which can't help. This part of a pod runs it locked down:

```yaml
spec:
  # A service called `augur-server` would otherwise set AUGUR_SERVER_PORT to an address.
  enableServiceLinks: false
  securityContext:
    runAsNonRoot: true
    fsGroup: 65532 # so that the server can write to the volume
  containers:
    - name: augur
      image: ghcr.io/douglaz/bitcoin-augur-rust:0.1.0
      env:
        - name: AUGUR_BITCOIN_RPC_URL
          value: http://bitcoind:8332
      envFrom:
        - secretRef:
            name: augur-login # AUGUR_BITCOIN_RPC_USERNAME and AUGUR_BITCOIN_RPC_PASSWORD
      ports:
        - containerPort: 8080
      readinessProbe:
        httpGet:
          path: /health
          port: 8080
      securityContext:
        readOnlyRootFilesystem: true
        allowPrivilegeEscalation: false
        capabilities:
          drop: [ALL]
      volumeMounts:
        - name: data
          mountPath: /data
  volumes:
    - name: data
      persistentVolumeClaim:
        claimName: augur-data
```

## An image from before 0.1.0

[The changelog](../CHANGELOG.md#if-you-used-an-image-from-before-this-release) says what changes and how to keep the snapshots.
