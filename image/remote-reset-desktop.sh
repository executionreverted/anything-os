# Resets the test desktop: deletes the tiles the agent produced and requests a new session (the boot prompt builds the first desktop).
rm -rf ~/artifacts/* ~/artifacts/.layout.json
echo "/new" >> ~/.local/state/os-shell/inbox
echo "desktop reset, new session requested"
