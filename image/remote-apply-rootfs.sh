# Installs the files from /tmp/rootfs.tar onto the system (sent by dev.ps1 sync).
set -e
sudo tar -xf /tmp/rootfs.tar -C / --no-same-owner
# Windows tar records every entry as world-writable (777, /usr and /etc included): give the rootfs
# entries the modes build-image.sh gives them (dirs 755, files 644, scripts 755).
tar -tf /tmp/rootfs.tar | sed 's|^\./||; s|/$||' | grep -v '^$' | sed 's|^|/|' > /tmp/rootfs.list
sudo bash -c 'while read -r p; do if [ -d "$p" ]; then chmod 755 "$p"; else chmod 644 "$p"; fi; done < /tmp/rootfs.list'
# The archive's "./" entry is / itself (the list above drops it as an empty path): never leave / 777.
sudo chmod 755 /
# polkit only reads rules from a directory its daemon can enter; keep the package's mode.
sudo chown root:polkitd /etc/polkit-1/rules.d 2>/dev/null && sudo chmod 750 /etc/polkit-1/rules.d
sudo chmod 755 /usr/local/bin/* /usr/local/sbin/*
sudo chown root:root /etc/os/opencode.json 2>/dev/null || true
sudo systemctl daemon-reload
echo "rootfs applied: $(grep -c . /tmp/rootfs.list) entries"
echo "note: os-session changes take effect when the shell session restarts (when os-session runs again)"
