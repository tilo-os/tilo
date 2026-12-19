#!/bin/bash
# Run only inside the image container with the offline deployment mounted.
# chpasswd reads one username:password line passed by disk-image.sh.
set -euo pipefail

u_name=$1
u_groups=$2
mount --bind /target-etc /etc
mount --bind /target-var /var
useradd -m ${u_groups:+-G "$u_groups"} -- "$u_name"
chpasswd

# Offline useradd and chpasswd replace the account files without
# SELinux labels. Include subordinate IDs and any shadow-utils backups.
paths=(/etc/passwd /etc/group /etc/shadow /etc/gshadow)
for file in /etc/{subuid,subgid} /etc/{passwd,group,shadow,gshadow,subuid,subgid}-; do
  if [[ -f $file ]]; then paths+=("$file"); fi
done

if [[ -f /usr/share/tilo/board-headless-session ]]; then
  board_wants=/etc/systemd/system/multi-user.target.wants
  board_session="$board_wants/tilo-board-headless-session@$u_name.service"
  install -d -m 0755 "$board_wants"
  ln -sfn /usr/lib/systemd/system/tilo-board-headless-session@.service "$board_session"
  paths+=("$board_session")
fi

# restorecon can silently do nothing without a mounted SELinux
# filesystem. Use the installed policy explicitly and verify the
# resulting labels, including the home created under /var/home.
fc=/etc/selinux/targeted/contexts/files/file_contexts
setfiles -F "$fc" "${paths[@]}" /var/home
matchpathcon -N -V -f "$fc" "${paths[@]}" /var/home "/var/home/$u_name"
