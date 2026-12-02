OSDROP - the partition that shows up when you plug the USB drive into Windows

update\   Files dropped here are installed on the next boot:
            os-shell              -> new shell binary
            *.pkg.tar.zst         -> Arch packages (pacman -U)
          Applied files are moved under update\applied\.

logs\     The system writes here every minute:
            health.json           -> health summary (GPU, services, network, render mode)
            os-shell.log          -> shell and session log
            journal-errors.txt    -> error logs from this boot
            drop.log              -> update history
