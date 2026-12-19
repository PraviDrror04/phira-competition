#!/usr/bin/env bash
set -Eeuo pipefail
umask 077
SRC="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET="/opt/phira-competition/server"
SERVICE="phira-competition"
NODE_BIN="${NODE_BIN:-/usr/bin/node}"
MODE="${1:---check}"
if [[ "$MODE" != "--check" && "$MODE" != "--apply" ]]; then
  echo "Usage: $0 --check | --apply"; exit 2
fi
FILES=(index.js competition-core.js bp-core.js manage-referees.js public/referee.html public/referee-v2.css public/referee-v2.js public/player.html)
[[ -f "$TARGET/index.js" && -d "$TARGET/data" ]] || { echo "Existing server/data not found at $TARGET; stop."; exit 1; }
[[ -d "$TARGET/node_modules" ]] || { echo "Existing Node dependencies not found; install original dependencies first."; exit 1; }
for file in "${FILES[@]}"; do [[ -f "$SRC/$file" ]] || { echo "Missing file: $file"; exit 1; }; done
NODE_PATH="$TARGET/node_modules" "$NODE_BIN" -e "for(const m of ['express','multer','ws'])require(m)"
"$NODE_BIN" --check "$SRC/index.js"
"$NODE_BIN" --check "$SRC/competition-core.js"
"$NODE_BIN" --check "$SRC/bp-core.js"
"$NODE_BIN" --check "$SRC/public/referee-v2.js"
NODE_PATH="$TARGET/node_modules" PHIRA_TEST_SHIM=0 "$NODE_BIN" --test "$SRC/tests/core.test.cjs" "$SRC/tests/http.test.cjs" "$SRC/tests/bp.test.cjs"
echo "Local regression checks passed with original server dependencies."
if [[ "$MODE" == "--check" ]]; then echo "No production files changed. Run --apply after all matches end and results are exported."; exit 0; fi
[[ "$(id -u)" == 0 ]] || { echo "Run --apply through root or sudo."; exit 1; }
echo "IMPORTANT: restart interrupts active matches; V2.1 persisted rooms and results will be retained."
echo "Finish all ongoing matches and export any results before proceeding."
echo "The existing data directory and .env will not be replaced."
read -r -p 'Type APPLY to confirm a maintenance window: ' confirm
[[ "$confirm" == APPLY ]] || { echo "Cancelled."; exit 1; }
exec 9>/opt/phira-competition/.v2-upgrade.lock
flock -n 9 || { echo "Another upgrade is running."; exit 1; }
STAMP="$(date +%Y%m%d-%H%M%S)"
BACKUP="/opt/phira-competition/backups/shencai-$STAMP"
mkdir -p "$BACKUP/code"
chmod 700 "$BACKUP"
for file in "${FILES[@]}"; do
  if [[ -f "$TARGET/$file" ]]; then
    mkdir -p "$BACKUP/code/$(dirname "$file")"
    cp -a -- "$TARGET/$file" "$BACKUP/code/$file"
  fi
done
# Full copy of existing data as a pre-upgrade backup. The service's original data stays in place.
tar -C "$TARGET" -czf "$BACKUP/data-before.tar.gz" data
rollback() {
  trap - ERR
  echo "Upgrade failed. Restoring previous code; data left untouched."
  for file in "${FILES[@]}"; do
    if [[ -f "$BACKUP/code/$file" ]]; then
      cp -a -- "$BACKUP/code/$file" "$TARGET/$file"
    else
      rm -f -- "$TARGET/$file"
    fi
  done
  systemctl restart "$SERVICE" || true
  echo "Backup: $BACKUP"
  exit 1
}
trap rollback ERR
for file in "${FILES[@]}"; do
  mkdir -p "$TARGET/$(dirname "$file")"
  install -m 0644 -- "$SRC/$file" "$TARGET/$file.v2-new"
  mv -f -- "$TARGET/$file.v2-new" "$TARGET/$file"
done
systemctl restart "$SERVICE"
healthy=false
for _ in {1..20}; do
  if curl --fail --silent --max-time 2 http://127.0.0.1:3000/api/health | grep -q '"version":"2.2.0-shencai"'; then healthy=true;break;fi
  sleep 1
done
if [[ "$healthy" != true ]];then rollback;fi
trap - ERR
echo "Upgrade succeeded. Existing uploads and resource packs retained."
echo "Backup: $BACKUP"
echo "Login page: /referee.html; existing management password uses admin."
