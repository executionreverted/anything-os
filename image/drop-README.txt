OSDROP - the partition that shows up when you plug the USB drive into Windows

logs\     The system checks every minute and writes here when something changed,
          and once more at shutdown:
            health.json           -> health summary (GPU, services, network, render mode)
            os-shell.log          -> shell and session log (the last 2000 lines)
            journal-errors.txt    -> error logs from this boot (the system keeps no logs of
                                     earlier boots, to spare the USB drive)

showcase-kit\  The promo video kit (SCRIPT.md); run its scripts with bash: bash /mnt/drop/showcase-kit/prep.sh check

Nothing placed on this partition is installed or run. OS updates come only as signed releases
(Settings > Updates).
