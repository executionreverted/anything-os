sudo pacman -S --noconfirm --needed ttf-jetbrains-mono inter-font >/dev/null 2>&1
fc-list | grep -ciE 'jetbrains|inter' | xargs echo "installed font files:"
