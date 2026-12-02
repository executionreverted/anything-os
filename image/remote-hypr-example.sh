ls /usr/share/hypr/ 2>&1
f=$(ls /usr/share/hypr/hyprland.* 2>/dev/null | head -1)
echo "== example: $f ($(wc -l < "$f") lines)"
grep -vE '^\s*(--|#)?\s*$' "$f" | grep -nE 'monitor|exec|general|gaps|border|col\.|rounding|blur|shadow|animation|bezier|input|kb_layout|misc|windowrule|window_rule|layerrule|bind|source|require|hl\.' | head -70 | cut -c1-160
