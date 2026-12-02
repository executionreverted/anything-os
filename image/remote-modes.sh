grep -hoE '[0-9]{3,4}x[0-9]{3,4} @ [0-9.]+ Hz' ~/.local/state/os-shell.log | sort -u | sort -t x -k1 -n | tail -n 12
