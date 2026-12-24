#!/bin/sh
set -eu
python3 - <<'PY'
from pathlib import Path
p=Path.home()/"Library/Caches/CockdexRust/candidate-peerlink-macos/native-ui/Cargo.toml"
s=p.read_text()
s=s.replace("peerlink={path= ../PeerLink}", "peerlink={path=\"../PeerLink\"}")
p.write_text(s)
PY
cd "$HOME/Library/Caches/CockdexRust/candidate-peerlink-macos"
cargo generate-lockfile --offline --manifest-path native-ui/Cargo.toml
sh package-native-macos.sh