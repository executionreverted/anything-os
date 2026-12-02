# Removes the os-agents test leftovers (fake HOME, fake agent, fixtures, screenshots); keeps /tmp/os-agents.
pgrep -f '^/tmp/osa-fake/claude' >/dev/null && pkill -f '^/tmp/osa-fake/claude'
rm -rf /tmp/osa-home /tmp/osa-fake /tmp/osa-fixtures.tar /tmp/osav-*.png /tmp/os-agents-en.log /tmp/os-agents-tr.log
df -h /tmp | tail -1; pgrep -fa 'os-agents|osa-fake' || echo "nothing of ours running"
