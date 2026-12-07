#!/bin/sh
# Install or upgrade the public instance as a systemd --user service on the
# serving box (dev2, user anthony, linger on). No root, no builds on the box.
#
# Run from a checkout on any machine with gh:
#   deploy/install-public.sh v0.4.0 dev2
set -eu
tag="${1:?usage: install-public.sh <tag> <ssh-host>}"
host="${2:?usage: install-public.sh <tag> <ssh-host>}"
repo="profullstack/reddttytui"
here="$(cd "$(dirname "$0")" && pwd)"
work="${CLAUDE_JOB_DIR:-$HOME/scratch}/reddttytui-deploy-$tag"

rm -rf "$work"; mkdir -p "$work"
gh release download "$tag" -R "$repo" -p 'reddttytui-linux-x86_64.tar.gz*' -D "$work"
(cd "$work" && sha256sum -c reddttytui-linux-x86_64.tar.gz.sha256 && tar xzf reddttytui-linux-x86_64.tar.gz)

cat > "$work/refresh-footer.sh" <<'EOF'
#!/bin/sh
# Render footers to a temp file; only replace the live one when it looks right.
set -u
cd "$HOME/apps/reddttytui-public"
./public-footer.sh reddttytui.pwa.pit.world > footer.html.new 2>/dev/null
if grep -q pfs-footer footer.html.new; then mv footer.html.new footer.html; else rm -f footer.html.new; fi
[ -f footer.html ] || : > footer.html
EOF
cat > "$work/reddttytui-public-refresh.service" <<'EOF'
[Unit]
Description=Restart ReddTTYtui public to refresh its footers
[Service]
Type=oneshot
ExecStart=/usr/bin/systemctl --user restart reddttytui-public.service
EOF
cat > "$work/reddttytui-public-refresh.timer" <<'EOF'
[Unit]
Description=Daily footer refresh for ReddTTYtui public
[Timer]
OnCalendar=*-*-* 04:10:00
Persistent=true
[Install]
WantedBy=timers.target
EOF

ssh "$host" 'mkdir -p ~/apps/reddttytui-public/config ~/apps/reddttytui-public/cache ~/.config/systemd/user'
scp -q "$work/reddttytui" "$host:apps/reddttytui-public/reddttytui.new"
scp -q "$here/../scripts/public-footer.sh" "$work/refresh-footer.sh" "$host:apps/reddttytui-public/"
scp -q "$here/reddttytui-public.service" "$work/reddttytui-public-refresh.service" "$work/reddttytui-public-refresh.timer" "$host:.config/systemd/user/"
ssh "$host" 'set -e
cd ~/apps/reddttytui-public
chmod 0755 reddttytui.new public-footer.sh refresh-footer.sh
mv reddttytui.new reddttytui
systemctl --user daemon-reload
systemctl --user enable --now reddttytui-public-refresh.timer
systemctl --user enable reddttytui-public.service
systemctl --user restart reddttytui-public.service
sleep 3
curl -fsS http://127.0.0.1:8821/api/health; echo'
rm -rf "$work"
