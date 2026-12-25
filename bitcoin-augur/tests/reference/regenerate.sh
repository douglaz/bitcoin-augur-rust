#!/bin/sh
# Records the answers of Block's published Augur 0.3.3 for the histories in scenarios.rs.
# Usage: regenerate.sh [--check]   (--check compares with the committed answers instead)
# Needs cargo, curl, sha256sum and Java 17 or later, all in the dev shell.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT

# Paths on Maven Central, pinned by SHA-256.
while read -r sha256 path; do
  curl -sSfL -o "$work/$(basename "$path")" "https://repo1.maven.org/maven2/$path"
  echo "$sha256  $work/$(basename "$path")" | sha256sum --check --quiet
done <<'JARS'
ec3246c97ed28069c33195ea04343b4cb3cf4b8ba77a0a299e53cf5dbdc6dd09 xyz/block/augur/0.3.3/augur-0.3.3.jar
1e56d7b058d28b65abd256b8458e3885b674c1d588fa43cd7d1cbb9c7ef2b308 org/apache/commons/commons-math3/3.6.1/commons-math3-3.6.1.jar
1bcc74e8ce84e2c25eaafde10f1248349cce3062b6e36978cbeec610db1e930a org/jetbrains/kotlin/kotlin-stdlib/2.1.20/kotlin-stdlib-2.1.20.jar
c84153a1edb213477a83f9e2651c59f487be1278cface84fbf91fab611339313 org/jetbrains/bio/viktor/1.2.0/viktor-1.2.0.jar
d3ef575e3e4979678dc01bf1dcce51021493b4d11fb7f1be8ad982877c16a1c0 org/slf4j/slf4j-api/1.7.36/slf4j-api-1.7.36.jar
JARS

cd "$here/../.."
SCENARIOS="$work/scenarios.tsv" cargo test --locked --test reference -- --ignored write_scenarios
java -cp "$work/*" "$here/Reference.java" "$work/scenarios.tsv" "$work/answers.tsv"
if [ "${1:-}" = --check ]; then
  cmp "$work/answers.tsv" "$here/answers-0.3.3.tsv"
  echo "The committed answers are what the jar says."
else
  cp "$work/answers.tsv" "$here/answers-0.3.3.tsv"
fi
