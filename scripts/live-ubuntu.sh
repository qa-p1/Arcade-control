#!/bin/bash
# live-ubuntu.sh <live_sources binary> <live_system binary>: the Linux live tests that need a real systemd machine,
# on a throwaway Ubuntu CI runner, never on a real machine. It runs as the runner user, which uses sudo only to set the
# runner up; the tests run as that normal user:
#   - installs and removals ask through pkexec, which a polkit rule answers; a wrapper logs one
#     `arcade-live-prompt` line per prompt, so the tests can check one prompt per job (SPEC §6);
#   - Flatpak: Control installs mpv from Flathub (user scope), then removes it with "Also remove its data": the data
#     goes to the Trash and Undo puts it back;
#   - Snap: install and remove (one prompt each);
#   - a systemd user unit, enabled and disabled through Control's plan (lingering gives the runner a user manager);
#   - snapper on a btrfs loop device: a pre/post pair around a real elevated change, in the same prompt;
#   - the rest of tests/live_system.rs (Startup, processes, storage, cleanup, System info).
set -euo pipefail
sources=$(realpath "$1")
system=$(realpath "$2")
me=$(id -un)
uid=$(id -u)

for i in 1 2 3; do
  sudo apt-get update -o Acquire::Retries=3 && \
    sudo DEBIAN_FRONTEND=noninteractive apt-get install -y flatpak accountsservice snapper btrfs-progs pkexec polkitd \
      dbus-user-session xdg-utils && break
  sleep 10
done

# polkit answers this user's requests without a password (runner only); the wrapper logs each prompt.
sudo mkdir -p /etc/polkit-1/rules.d
sudo tee /etc/polkit-1/rules.d/10-arcade-live.rules >/dev/null <<EOF
polkit.addRule(function(action, subject) {
  if (subject.user == "$me") { return polkit.Result.YES; }
});
EOF
prompts=/tmp/polkit-prompts.log
: > "$prompts"; chmod 666 "$prompts"
if [ ! -e /usr/bin/pkexec.real ]; then
  sudo mv /usr/bin/pkexec /usr/bin/pkexec.real
  printf '#!/bin/sh\necho "arcade-live-prompt $*" >> %s\nexec /usr/bin/pkexec.real "$@"\n' "$prompts" | sudo tee /usr/bin/pkexec >/dev/null
  sudo chmod 755 /usr/bin/pkexec
fi
sudo systemctl restart polkit 2>/dev/null || sudo systemctl restart polkitd 2>/dev/null || true

# A user manager and session bus for the runner user, as a desktop login has.
sudo loginctl enable-linger "$me"
export XDG_RUNTIME_DIR=/run/user/$uid
for i in $(seq 30); do [ -S "$XDG_RUNTIME_DIR/bus" ] && break; sleep 1; done
export DBUS_SESSION_BUS_ADDRESS=unix:path=$XDG_RUNTIME_DIR/bus
systemctl --user is-system-running || true

# snapper with a root config on a btrfs loop device (the runner's / is ext4).
if [ ! -e /etc/snapper/configs/root ]; then
  truncate -s 1G /tmp/arcade-btrfs.img
  mkfs.btrfs -q /tmp/arcade-btrfs.img
  sudo mkdir -p /srv/arcade-btrfs
  sudo mount -o loop /tmp/arcade-btrfs.img /srv/arcade-btrfs
  sudo snapper -c root create-config /srv/arcade-btrfs
  sudo snapper -c root set-config "ALLOW_USERS=$me" SYNC_ACL=yes
fi
snapper -c root list

# Flathub for the user, and mpv's data as a user's machine would have it.
for i in 1 2 3; do flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo && break; sleep 10; done
flatpak update --user --appstream -y >/dev/null 2>&1 || true
mkdir -p ~/.var/app/io.mpv.Mpv/config/mpv
printf 'volume=70\n' > ~/.var/app/io.mpv.Mpv/config/mpv/mpv.conf

status=0
ARCADE_CONTROL_LIVE_PROMPTS=$prompts ARCADE_CONTROL_LIVE="${LIVE_PAIRS:-flatpak:io.mpv.Mpv+data,snap:hello-world}" \
  "$sources" --nocapture --test-threads=1 || status=$?
ARCADE_CONTROL_LIVE_PROMPTS=$prompts ARCADE_CONTROL_LIVE_SYSTEM=1 ARCADE_CONTROL_LIVE_SNAPPER=1 \
  "$system" --nocapture --test-threads=1 || status=$?
echo "--- password prompts (polkit) ---"
grep arcade-live-prompt "$prompts" || true
echo "--- snapper ---"
snapper -c root list || true
exit $status
