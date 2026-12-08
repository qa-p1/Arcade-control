#!/bin/sh
# live-arch.sh <live_sources binary> [<live_system binary>]: Control's live source tests on Arch as a normal desktop user would meet them.
# Runs as root inside a throwaway Arch container (CI, or `docker run --privileged`), never on a real machine:
#   - a user `tester` runs the tests; installs and removals ask through pkexec, which a polkit rule answers, and a
#     wrapper logs one `arcade-live-prompt` line per prompt, so the test can check one prompt per job;
#   - pacman (repo), the AUR (makepkg after the PKGBUILD review), an AppImage with its launcher, an app with its own
#     uninstaller (like AB Download Manager), pipx and npm. Flatpak needs a desktop's system services
#     (AccountsService): it runs on the Ubuntu runner, see scripts/live-ubuntu.sh.
set -eu
bin=$(realpath "$1")
sys=${2:+$(realpath "$2")}

# A full upgrade first: never -Sy alone.
for i in 1 2 3; do pacman -Syu --noconfirm --needed base-devel git polkit python-pipx nodejs npm sudo && break; sleep 10; done

id tester >/dev/null 2>&1 || useradd -m tester
home=/home/tester

# polkit answers tester's pkexec without a password; a root-owned wrapper in front of the real pkexec logs each
# prompt (container only).
mkdir -p /etc/polkit-1/rules.d
cat > /etc/polkit-1/rules.d/10-arcade-live.rules <<'EOF'
polkit.addRule(function(action, subject) {
  if (action.id == "org.freedesktop.policykit.exec" && subject.user == "tester") {
    return polkit.Result.YES;
  }
});
EOF
prompts=/tmp/polkit-prompts.log
: > "$prompts"; chmod 666 "$prompts"
if [ ! -e /usr/bin/pkexec.real ]; then
  mv /usr/bin/pkexec /usr/bin/pkexec.real
  printf '#!/bin/sh\necho "arcade-live-prompt $*" >> %s\nexec /usr/bin/pkexec.real "$@"\n' "$prompts" > /usr/bin/pkexec
  chmod 755 /usr/bin/pkexec
fi
mkdir -p /run/dbus
[ -S /run/dbus/system_bus_socket ] || dbus-daemon --system --fork
/usr/lib/polkit-1/polkitd --no-debug >/tmp/polkitd.log 2>&1 &
sleep 2

as_tester() { su tester -s /bin/sh -c "cd $home && $*"; }

# An AppImage with its launcher, as AppImageLauncher or Gear Lever leave them.
as_tester "mkdir -p Applications .local/share/applications && cp /usr/bin/true Applications/LiveApp-1.0-x86_64.AppImage"
as_tester "printf '[Desktop Entry]\nType=Application\nName=Live App\nExec=$home/Applications/LiveApp-1.0-x86_64.AppImage %%U\n' > .local/share/applications/appimagekit_liveapp.desktop"

# An app with its own uninstaller, laid out like AB Download Manager's.
as_tester "mkdir -p .local/share/LiveTool/bin && cp /usr/bin/true .local/share/LiveTool/bin/livetool"
as_tester "printf '#!/bin/sh\nrm -rf \"\$HOME/.local/share/LiveTool\" \"\$HOME/.local/share/applications/livetool.desktop\"\n' > .local/share/LiveTool/uninstall.sh && chmod +x .local/share/LiveTool/uninstall.sh"
as_tester "printf '[Desktop Entry]\nType=Application\nName=Live Tool\nExec=$home/.local/share/LiveTool/bin/livetool\n' > .local/share/applications/livetool.desktop"

# pipx and npm, installed with their own tools (Control removes them).
as_tester "pipx install cowsay >/dev/null"
as_tester "npm config set prefix $home/.npm-global && for i in 1 2 3; do npm install -g is-number >/dev/null && break; sleep 10; done"

cp "$bin" /tmp/live_sources && chmod 755 /tmp/live_sources
status=0
as_tester "PATH=$home/.local/bin:$home/.npm-global/bin:\$PATH ARCADE_CONTROL_LIVE_PROMPTS=$prompts \
  ARCADE_CONTROL_LIVE='${LIVE_PAIRS:-pacman:cowsay,aur:pfetch,appimage=Live App,manual=Live Tool,pipx=cowsay,npm=is-number}' \
  /tmp/live_sources --nocapture --test-threads=1" || status=$?
if [ -n "$sys" ]; then
  cp "$sys" /tmp/live_system && chmod 755 /tmp/live_system
  as_tester "ARCADE_CONTROL_LIVE_SYSTEM=1 /tmp/live_system --nocapture --test-threads=1" || status=$?
fi
echo "--- password prompts (polkit) ---"
grep arcade-live-prompt "$prompts" || true
exit $status
