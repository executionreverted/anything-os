# Installs the files from /tmp/rootfs.tar onto the system (sent by dev.ps1 sync).
set -e
sudo tar -xf /tmp/rootfs.tar -C / --no-same-owner
sudo chown root:root /etc/os/opencode.json 2>/dev/null || true
sudo chmod 755 /usr/local/bin/os-session /usr/local/bin/os-health /usr/local/bin/os-shell-start /usr/local/sbin/* 2>/dev/null || true
sudo systemctl daemon-reload
echo "rootfs applied: $(tar -tf /tmp/rootfs.tar | grep -v '/$' | wc -l) files"
echo "note: os-session changes take effect when the shell session restarts (when os-session runs again)"
