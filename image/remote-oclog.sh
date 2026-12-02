f=$(ls -t ~/.local/share/opencode/log/*.log 2>/dev/null | head -1)
echo "log: $f"
grep -avE 'level=DEBUG' "$f" | tail -n "${1:-25}" | cut -c1-260
