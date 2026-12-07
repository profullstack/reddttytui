#!/bin/sh
# Render the public instance's footer fragment for `reddttytui serve --footer`:
# the Profullstack webring row (@profullstack/footer), then the pit.world
# footer last, per the fleet footer rule. Re-run after either template changes.
#
#   scripts/public-footer.sh reddttytui.pwa.pit.world > footer.html
set -eu
host="${1:-reddttytui.pwa.pit.world}"
repo="https://github.com/profullstack/reddttytui"

npx -y @profullstack/footer html \
  --site "https://$host/" \
  --name ReddTTYtui \
  --since 2026 \
  --link "Source=$repo" \
  --link "Download=$repo/releases/latest"

curl -fsS --max-time 5 "https://pit.world/snippets/footer.html?site=$host" || true
