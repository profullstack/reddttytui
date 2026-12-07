#!/bin/bash
# Custom deb postinst for ReddTTYtui (replaces electron-builder's template).
#
# The template chmods chrome-sandbox 0755 whenever `unshare --user true`
# works. Run as root during install that test passes even on Ubuntu 24.04+,
# where AppArmor blocks unprivileged user namespaces for normal users, and the
# app then dies with "The SUID sandbox helper binary was found, but is not
# configured correctly". Always make the helper SUID root instead.

APP_DIR='/opt/ReddTTYtui'
EXE='reddttytui-desktop'

if type update-alternatives >/dev/null 2>&1; then
    if [ -L "/usr/bin/$EXE" ] && [ -e "/usr/bin/$EXE" ] && [ "$(readlink "/usr/bin/$EXE")" != "/etc/alternatives/$EXE" ]; then
        rm -f "/usr/bin/$EXE"
    fi
    update-alternatives --install "/usr/bin/$EXE" "$EXE" "$APP_DIR/$EXE" 100 || ln -sf "$APP_DIR/$EXE" "/usr/bin/$EXE"
else
    ln -sf "$APP_DIR/$EXE" "/usr/bin/$EXE"
fi

if [ -f "$APP_DIR/chrome-sandbox" ]; then
    chown root:root "$APP_DIR/chrome-sandbox" || true
    chmod 4755 "$APP_DIR/chrome-sandbox" || true
fi

if hash update-mime-database 2>/dev/null; then
    update-mime-database /usr/share/mime || true
fi
if hash update-desktop-database 2>/dev/null; then
    update-desktop-database /usr/share/applications || true
fi
if hash gtk-update-icon-cache 2>/dev/null; then
    gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi

exit 0
