#!/bin/bash
# Keeps a free-team ("Personal Team") build of the OpenPlug iOS app installed on an
# iPhone. Apple signs such builds for 7 days only. Run every 15 minutes by a launchd
# agent, this script rebuilds the app with fresh provisioning profiles once the installed
# one has less than RENEW_HOURS left, and installs it the next time the iPhone is
# reachable (Wi-Fi or USB) and unlocked. The app's data stays on the phone through the
# install; it is also copied to the Mac first. The app is started again right after.
#
#   auto-renew.sh status                 the installed build, its expiry, the iPhone
#   auto-renew.sh auto                   what the agent runs: renew when due
#   auto-renew.sh now                    renew right away
#   auto-renew.sh install-agent [--device ID] [--ref REF] [--team TEAM]
#                                        set up the agent (and copy this script to it)
#   auto-renew.sh remove-agent           stop and remove the agent
#
# The build comes from a separate git worktree at REF (default: main), so the working
# tree you edit is never touched. Settings live in $OPENPLUG_RENEW_HOME/config
# (default ~/.local/share/openplug-renew/config); see install_agent below.
#
# Needs: Xcode signed in to the Apple account of the team, xcodegen, rustup with the
# aarch64-apple-ios target (see apple/README.md), and the iPhone paired with this Mac.
set -euo pipefail
shopt -s nullglob

HOME_DIR=${OPENPLUG_RENEW_HOME:-$HOME/.local/share/openplug-renew}
CONFIG=$HOME_DIR/config
LOG=$HOME_DIR/renew.log
LABEL=org.openplug.renew
PLIST=$HOME/Library/LaunchAgents/$LABEL.plist
PROFILES="$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles"
APP_ID=org.openplug.app

# launchd starts us with a bare PATH
PATH=/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin
for brew in /opt/homebrew/bin/brew /usr/local/bin/brew; do
    if [ -x "$brew" ]; then
        rustup_prefix=$("$brew" --prefix rustup 2>/dev/null || true)
        [ -n "$rustup_prefix" ] && PATH="$rustup_prefix/bin:$HOME/.cargo/bin:$PATH"
        break
    fi
done
export PATH

# Settings (overridden by $CONFIG)
REPO=""
REF=main
TEAM=""
DEVICE=""
CONFIGURATION=Debug
WITH_WATCH=0        # 1 = also build the watch app (needs the watchOS platform in Xcode)
RENEW_HOURS=72      # renew when the installed build has less than this left
URGENT_HOURS=12     # below this, install even on a locked iPhone
KEEP_BACKUPS=3
[ -f "$CONFIG" ] && . "$CONFIG"

mkdir -p "$HOME_DIR"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

# --- small helpers -------------------------------------------------------------------

log() {
    printf '%s %s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$*" >>"$LOG"
    if [ -t 1 ]; then printf '%s\n' "$*"; fi
}

die() { log "error: $*"; exit 1; }

notify() {
    log "notify: $1"
    osascript -e 'on run argv' \
        -e 'display notification (item 1 of argv) with title "OpenPlug"' \
        -e 'end run' "$1" >/dev/null 2>&1 || true
}

# notify_every KEY HOURS MESSAGE: at most once per HOURS for the same KEY
notify_every() {
    local stamp="$HOME_DIR/state/notified-$1" now
    now=$(date +%s)
    mkdir -p "$HOME_DIR/state"
    if [ -f "$stamp" ] && [ $((now - $(cat "$stamp"))) -lt $(($2 * 3600)) ]; then
        log "(not repeated) $3"
        return 0
    fi
    echo "$now" >"$stamp"
    notify "$3"
}

iso_to_epoch() { date -j -u -f '%Y-%m-%dT%H:%M:%SZ' "$1" +%s; }
when() { date -r "$1" '+%-d. %-m. %H:%M'; }
hours_until() { echo $((($1 - $(date +%s)) / 3600)); }

profile_value() { # FILE KEYPATH
    security cms -D -i "$1" 2>/dev/null | plutil -extract "$2" raw -o - - 2>/dev/null || true
}

profile_expiry() { # FILE -> epoch, 0 if unreadable
    local d
    d=$(profile_value "$1" ExpirationDate)
    if [ -n "$d" ]; then iso_to_epoch "$d"; else echo 0; fi
}

# The earliest expiry of the profiles inside an app bundle (app, extensions, watch app).
bundle_expiry() {
    local min=0 f e
    while IFS= read -r f; do
        e=$(profile_expiry "$f")
        if [ "$min" = 0 ] || [ "$e" -lt "$min" ]; then min=$e; fi
    done < <(find "$1" -name embedded.mobileprovision)
    echo "$min"
}

# The cached profiles of this app and its extensions, one path per line.
our_profiles() {
    local f id
    for f in "$PROFILES"/*.mobileprovision "$PROFILES"/*.provisionprofile; do
        id=$(profile_value "$f" Entitlements.application-identifier)
        case "$id" in "$TEAM.$APP_ID" | "$TEAM.$APP_ID".*) echo "$f" ;; esac
    done
}

# The newest cached profile of the app itself: the one Xcode signs with.
cached_app_expiry() {
    local best=0 f e
    while IFS= read -r f; do
        [ "$(profile_value "$f" Entitlements.application-identifier)" = "$TEAM.$APP_ID" ] || continue
        e=$(profile_expiry "$f")
        if [ "$e" -gt "$best" ]; then best=$e; fi
    done < <(our_profiles)
    echo "$best"
}

# When the build on the iPhone expires, as this script last installed it. Before its
# first install it takes over a build installed by hand: that one was signed with the
# newest cached profile.
phone_expiry() {
    if [ ! -f "$HOME_DIR/installed" ]; then
        printf 'EXPIRY=%s\nCOMMIT=%s\nINSTALLED=%s\n' "$(cached_app_expiry)" "by-hand" 0 \
            >"$HOME_DIR/installed"
    fi
    (. "$HOME_DIR/installed" && echo "$EXPIRY")
}

devicectl() { xcrun devicectl "$@" --timeout 60; }

# Sets REACHABLE and LOCKED (1/0).
probe_device() {
    REACHABLE=0 LOCKED=1
    if devicectl device info lockState --device "$DEVICE" --json-output "$TMP/lock.json" \
        >"$TMP/lock.out" 2>&1; then
        REACHABLE=1
        [ "$(jq -r '.result.passcodeRequired' "$TMP/lock.json")" = false ] && LOCKED=0
    fi
    return 0
}

app_running() {
    devicectl device info processes --device "$DEVICE" --json-output "$TMP/ps.json" \
        >/dev/null 2>&1 || return 1
    jq -e '.result.runningProcesses[]? | select(.executable // "" | test("/OpenPlug.app/"))' \
        "$TMP/ps.json" >/dev/null
}

xcode_ready() {
    if ! xcodebuild -license check >/dev/null 2>&1; then
        notify_every license 12 "Xcode was updated and its licence is not accepted, so the app cannot be renewed. Run: sudo xcodebuild -license accept"
        return 1
    fi
    if ! xcodebuild -checkFirstLaunchStatus >/dev/null 2>&1; then
        notify_every firstlaunch 12 "Xcode needs its first-launch setup. Open Xcode once (or run: sudo xcodebuild -runFirstLaunch)."
        return 1
    fi
}

# --- build ---------------------------------------------------------------------------

READY=$HOME_DIR/ready

ready_expiry() {
    if [ -f "$READY/info" ]; then (. "$READY/info" && echo "$EXPIRY"); else echo 0; fi
}

# A ready build is worth installing while it has clearly more time left than the window.
ready_is_fresh() {
    [ "$(hours_until "$(ready_expiry)")" -gt $((RENEW_HOURS + 1)) ]
}

# Moves the cached profiles aside so that Xcode asks Apple for new ones.
stash_profiles() {
    STASH=$HOME_DIR/old-profiles/$(date +%Y%m%d-%H%M%S)
    mkdir -p "$STASH"
    local f
    while IFS= read -r f; do mv "$f" "$STASH/"; done < <(our_profiles)
}

# After a failed build: put back the old profiles that got no replacement.
unstash_profiles() {
    local f id have
    for f in "$STASH"/*; do
        id=$(profile_value "$f" Entitlements.application-identifier)
        have=0
        while IFS= read -r g; do
            [ "$(profile_value "$g" Entitlements.application-identifier)" = "$id" ] && have=1
        done < <(our_profiles)
        [ "$have" = 0 ] && mv "$f" "$PROFILES/"
    done
    rmdir "$STASH" 2>/dev/null || true
}

prune() { # DIR KEEP: remove all but the newest KEEP entries
    local n=0 d
    for d in $(ls -1t "$1" 2>/dev/null); do
        n=$((n + 1))
        [ "$n" -gt "$2" ] && rm -rf "${1:?}/$d"
    done
    return 0
}

build() {
    local src=$HOME_DIR/src stamp buildlog spec app exp commit
    stamp=$(date +%Y%m%d-%H%M%S)
    mkdir -p "$HOME_DIR/logs"
    buildlog=$HOME_DIR/logs/build-$stamp.log
    log "building $REF (log: $buildlog)"

    # (this runs inside `ensure_ready || …`, where bash ignores `set -e`: check each step)
    git -C "$REPO" worktree prune >>"$buildlog" 2>&1
    if [ ! -e "$src/.git" ]; then
        git -C "$REPO" worktree add --detach "$src" "$REF" >>"$buildlog" 2>&1
    else
        git -C "$src" checkout --quiet --detach --force "$REF" >>"$buildlog" 2>&1
    fi || { build_failed "$buildlog" "checking out $REF failed"; return 1; }
    commit=$(git -C "$src" rev-parse --short HEAD) ||
        { build_failed "$buildlog" "git failed"; return 1; }

    (cd "$src/apple" && nice -n 10 ./build-core.sh) >>"$buildlog" 2>&1 ||
        { build_failed "$buildlog" "the Rust core did not build"; return 1; }

    spec=project.yml
    if [ "$WITH_WATCH" != 1 ]; then
        # the same project without the watch app as a dependency of the iPhone app
        awk '/^ *- target: OpenPlugWatch$/ { skip = 1; next }
             skip && /^ *platformFilter:/ { skip = 0; next }
             { skip = 0; print }' "$src/apple/project.yml" >"$src/apple/project-renew.yml"
        spec=project-renew.yml
    fi
    (cd "$src/apple" && xcodegen generate --spec "$spec") >>"$buildlog" 2>&1 ||
        { build_failed "$buildlog" "xcodegen failed"; return 1; }

    stash_profiles
    if ! xcodebuild_app "$src" "$buildlog"; then
        if grep -q 'is not installed' "$buildlog"; then
            log "the iOS platform is missing in Xcode; downloading it"
            notify "Downloading the iOS platform for the new Xcode (several GB) to renew OpenPlug."
            if xcodebuild -downloadPlatform iOS >>"$buildlog" 2>&1 &&
                xcodebuild_app "$src" "$buildlog"; then
                :
            else
                unstash_profiles
                build_failed "$buildlog" "the build failed after downloading the iOS platform"
                return 1
            fi
        else
            unstash_profiles
            build_failed "$buildlog" "the build failed"
            return 1
        fi
    fi
    prune "$HOME_DIR/old-profiles" 5

    app=$src/apple/build/Build/Products/$CONFIGURATION-iphoneos/OpenPlug.app
    exp=$(bundle_expiry "$app")
    if [ "$(hours_until "$exp")" -le $((RENEW_HOURS + 1)) ]; then
        build_failed "$buildlog" "Apple returned profiles that expire $(when "$exp") (no renewal)"
        return 1
    fi
    rm -rf "$READY"
    mkdir -p "$READY" && ditto "$app" "$READY/OpenPlug.app" ||
        { build_failed "$buildlog" "copying the build failed"; return 1; }
    printf 'EXPIRY=%s\nCOMMIT=%s\nBUILT=%s\n' "$exp" "$commit" "$(date +%s)" >"$READY/info"
    rm -f "$HOME_DIR/state/build-failed"
    prune "$HOME_DIR/logs" 10
    log "build $commit ready, signed until $(when "$exp")"
}

xcodebuild_app() { # SRC LOG
    (cd "$1/apple" && nice -n 10 xcodebuild -project OpenPlug.xcodeproj -scheme OpenPlug \
        -configuration "$CONFIGURATION" -destination generic/platform=iOS \
        -derivedDataPath build -allowProvisioningUpdates DEVELOPMENT_TEAM="$TEAM" build) \
        >>"$2" 2>&1
}

build_failed() { # LOG REASON
    mkdir -p "$HOME_DIR/state"
    date +%s >"$HOME_DIR/state/build-failed"
    if grep -qiE 'no account|sign in|session (has )?expired|unable to log in|authenticat' "$1"; then
        notify_every account 12 "OpenPlug renewal: Xcode is not signed in to the Apple account. Open Xcode › Settings › Accounts and sign in."
    else
        notify_every build 6 "OpenPlug renewal: $2. Log: $1"
    fi
    log "build failed: $2"
}

# Builds unless a fresh build is ready; after a failure waits before trying again.
ensure_ready() {
    ready_is_fresh && return 0
    local failed=$HOME_DIR/state/build-failed wait=3
    [ "$(hours_until "$(phone_expiry)")" -le "$URGENT_HOURS" ] && wait=1
    if [ "${FORCE:-0}" != 1 ] && [ -f "$failed" ] &&
        [ $(($(date +%s) - $(cat "$failed"))) -lt $((wait * 3600)) ]; then
        log "last build failed recently; trying again later"
        return 1
    fi
    build
}

# --- install -------------------------------------------------------------------------

# Returns 2 when it failed because the iPhone got locked (the developer disk image,
# mounted again after each Xcode update, needs an unlocked iPhone).
backup_data() {
    local dest
    dest=$HOME_DIR/backups/$(date +%Y%m%d-%H%M%S)
    mkdir -p "$dest"
    for p in "Library/Application Support" Documents; do
        mkdir -p "$dest/$p"
        if ! devicectl device copy from --device "$DEVICE" --domain-type appDataContainer \
            --domain-identifier "$APP_ID" --source "$p" --destination "$dest/$p" \
            >"$TMP/copy.out" 2>&1; then
            cat "$TMP/copy.out" >>"$LOG"
            rm -rf "$dest"
            grep -q 'device is locked' "$TMP/copy.out" && return 2
            return 1
        fi
    done
    prune "$HOME_DIR/backups" "$KEEP_BACKUPS"
    log "app data backed up to $dest"
}

launch_app() {
    if devicectl device process launch --device "$DEVICE" "$APP_ID" >>"$LOG" 2>&1; then
        rm -f "$HOME_DIR/state/launch-pending"
        log "app started"
        return 0
    fi
    return 1
}

install_ready() {
    local exp commit
    exp=$(ready_expiry)
    commit=$(. "$READY/info" && echo "$COMMIT")
    log "installing $commit (signed until $(when "$exp"))"
    if ! devicectl device install app --device "$DEVICE" "$READY/OpenPlug.app" \
        >"$TMP/install.out" 2>&1; then
        cat "$TMP/install.out" >>"$LOG"
        if grep -q 'device is locked' "$TMP/install.out"; then
            log "install failed: the iPhone is locked; will try again"
        else
            notify_every install 3 "OpenPlug renewal: installing on the iPhone failed (see $LOG)."
        fi
        return 0
    fi
    printf 'EXPIRY=%s\nCOMMIT=%s\nINSTALLED=%s\n' "$exp" "$commit" "$(date +%s)" \
        >"$HOME_DIR/installed"
    mkdir -p "$HOME_DIR/state"
    date +%s >"$HOME_DIR/state/launch-pending"
    if [ "$LOCKED" = 0 ] && launch_app; then
        notify "OpenPlug on the iPhone was renewed, it now runs until $(when "$exp")."
    else
        notify "OpenPlug on the iPhone was renewed (until $(when "$exp")). Open it once so it records trips again."
    fi
}

# After an install on a locked iPhone: start the app as soon as the phone is unlocked.
finish_pending_launch() {
    local pending=$HOME_DIR/state/launch-pending
    [ -f "$pending" ] || return 0
    if [ $(($(date +%s) - $(cat "$pending"))) -gt $((24 * 3600)) ]; then
        rm -f "$pending"
        return 0
    fi
    probe_device
    [ "$REACHABLE" = 1 ] || return 0
    if app_running; then
        rm -f "$pending"
        log "app is running again"
    elif [ "$LOCKED" = 0 ]; then
        launch_app || true
    fi
}

# --- commands ------------------------------------------------------------------------

check_config() {
    [ -n "$REPO" ] && [ -d "$REPO/.git" ] || die "REPO is not set in $CONFIG (run install-agent)"
    [ -n "$DEVICE" ] || die "DEVICE is not set in $CONFIG (run install-agent)"
    if [ -z "$TEAM" ] && [ -f "$REPO/captures/apple-team.txt" ]; then
        TEAM=$(tr -d '[:space:]' <"$REPO/captures/apple-team.txt")
    fi
    [ -n "$TEAM" ] || die "TEAM is not set in $CONFIG"
}

waiting_for_unlock() { # HOURS_LEFT EXPIRY
    log "iPhone is locked; waiting until it is unlocked"
    if [ "$1" -le 24 ]; then
        notify_every unlock 6 "Unlock the iPhone near this Mac so OpenPlug can be renewed (it stops working $(when "$2"))."
    fi
}

renew() { # FORCE=1 builds and installs even when not due
    check_config
    local exp left
    exp=$(phone_expiry)
    left=$(hours_until "$exp")

    finish_pending_launch
    if [ "${FORCE:-0}" != 1 ] && [ "$left" -gt "$RENEW_HOURS" ]; then
        return 0
    fi
    log "the iPhone build expires $(when "$exp") (${left} h left)"
    xcode_ready || return 0
    if [ "${FORCE:-0}" = 1 ] && [ -f "$READY/info" ] &&
        [ "$(ready_expiry)" -le "$exp" ]; then
        rm -rf "$READY"
    fi
    ensure_ready || return 0
    if [ "$(ready_expiry)" -le "$exp" ]; then
        log "the ready build is not signed for longer than the installed one"
        return 0
    fi

    probe_device
    if [ "$REACHABLE" = 0 ]; then
        log "iPhone not reachable"
        if [ "$left" -le 24 ]; then
            notify_every reach 6 "OpenPlug on the iPhone stops working $(when "$exp"). Bring the iPhone to this Mac's Wi-Fi (or plug it in) and unlock it to renew."
        fi
        return 0
    fi
    if [ "$LOCKED" = 1 ] && [ "${FORCE:-0}" = 1 ] && [ -t 1 ]; then
        echo "Unlock the iPhone (waiting up to 2 minutes)…"
        local i
        for i in $(seq 24); do
            sleep 5
            probe_device
            [ "$LOCKED" = 0 ] && break
        done
    fi
    if [ "$LOCKED" = 1 ] && [ "$left" -gt "$URGENT_HOURS" ]; then
        waiting_for_unlock "$left" "$exp"
        return 0
    fi
    local rc=0
    backup_data || rc=$?
    if [ "$rc" = 2 ] && [ "$left" -gt "$URGENT_HOURS" ]; then
        waiting_for_unlock "$left" "$exp"
        return 0
    elif [ "$rc" != 0 ]; then
        log "backup of the app data failed"
        if [ "$left" -gt "$URGENT_HOURS" ]; then
            notify_every backup 6 "OpenPlug renewal: copying the app data off the iPhone failed; will try again."
            return 0
        fi
        log "installing anyway: little time left"
    fi
    install_ready
}

status() {
    check_config
    local exp left
    exp=$(phone_expiry)
    left=$(hours_until "$exp")
    (
        . "$HOME_DIR/installed"
        if [ "$COMMIT" = by-hand ]; then
            echo "iPhone build: installed by hand (expiry from Xcode's cached profile)"
        else
            echo "iPhone build: $COMMIT, installed by this script $(when "$INSTALLED")"
        fi
    )
    echo "Expires: $(when "$exp") ($left h left; renewal starts at $RENEW_HOURS h)"
    if [ -f "$READY/info" ]; then
        echo "Ready build: $(. "$READY/info" && echo "$COMMIT"), signed until $(when "$(ready_expiry)")"
    else
        echo "Ready build: none"
    fi
    [ -f "$HOME_DIR/state/launch-pending" ] && echo "Waiting to start the app after an install"
    probe_device
    if [ "$REACHABLE" = 1 ]; then
        echo "iPhone: reachable, $([ "$LOCKED" = 1 ] && echo locked || echo unlocked)"
    else
        echo "iPhone: not reachable ($(tail -1 "$TMP/lock.out"))"
    fi
    if launchctl print "gui/$(id -u)/$LABEL" >/dev/null 2>&1; then
        echo "Agent: running every 15 minutes"
    else
        echo "Agent: not installed"
    fi
    echo "Log: $LOG"
}

install_agent() {
    local here repo ref=$REF team="" device=""
    here=$(cd "$(dirname "$0")" && pwd)
    if [ "$here" = "$HOME_DIR" ]; then
        repo=$REPO # run from the agent's copy
    else
        repo=$(git -C "$here" rev-parse --show-toplevel)
    fi
    while [ $# -gt 0 ]; do
        case "$1" in
        --device) device=$2; shift 2 ;;
        --ref) ref=$2; shift 2 ;;
        --team) team=$2; shift 2 ;;
        *) die "unknown option $1" ;;
        esac
    done
    if [ -z "$device" ]; then
        xcrun devicectl list devices --json-output "$TMP/devices.json" >/dev/null
        device=$(jq -r '[.result.devices[] | select(.hardwareProperties.deviceType == "iPhone")][0].identifier // empty' "$TMP/devices.json")
        [ -n "$device" ] || die "no paired iPhone found; pass --device ID (xcrun devicectl list devices)"
    fi

    cat >"$CONFIG" <<EOF
# Settings of auto-renew.sh (see the top of that script)
REPO="$repo"
REF="$ref"
DEVICE="$device"
TEAM="$team"  # empty: read from \$REPO/captures/apple-team.txt
CONFIGURATION=$CONFIGURATION
WITH_WATCH=$WITH_WATCH
RENEW_HOURS=$RENEW_HOURS
URGENT_HOURS=$URGENT_HOURS
KEEP_BACKUPS=$KEEP_BACKUPS
EOF
    if [ "$here" != "$HOME_DIR" ]; then
        cp "$here/auto-renew.sh" "$HOME_DIR/auto-renew.sh"
        chmod +x "$HOME_DIR/auto-renew.sh"
    fi

    mkdir -p "$(dirname "$PLIST")"
    cat >"$PLIST" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>$LABEL</string>
    <key>ProgramArguments</key>
    <array>
        <string>/bin/bash</string>
        <string>$HOME_DIR/auto-renew.sh</string>
        <string>auto</string>
    </array>
    <key>StartInterval</key>
    <integer>900</integer>
    <key>RunAtLoad</key>
    <true/>
    <key>StandardOutPath</key>
    <string>$HOME_DIR/agent.log</string>
    <key>StandardErrorPath</key>
    <string>$HOME_DIR/agent.log</string>
</dict>
</plist>
EOF
    launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
    launchctl bootstrap "gui/$(id -u)" "$PLIST"
    log "agent installed: device $device, $repo at $ref"
    echo "Settings: $CONFIG"
}

remove_agent() {
    launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
    rm -f "$PLIST"
    log "agent removed (settings, builds and backups stay in $HOME_DIR)"
}

with_lock() {
    local lock=$HOME_DIR/lock pid
    if ! mkdir "$lock" 2>/dev/null; then
        pid=$(cat "$lock/pid" 2>/dev/null || true)
        if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
            [ -t 1 ] && echo "another run (pid $pid) is busy"
            return 0
        fi
        rm -rf "$lock"
        mkdir "$lock"
    fi
    echo $$ >"$lock/pid"
    trap 'rm -rf "$TMP" "$HOME_DIR/lock"' EXIT
    "$@"
}

# keep the log short
if [ -f "$LOG" ] && [ "$(wc -c <"$LOG")" -gt 1000000 ]; then
    tail -n 3000 "$LOG" >"$LOG.tmp" && mv "$LOG.tmp" "$LOG"
fi

case "${1:-status}" in
status) status ;;
auto) with_lock renew ;;
now) FORCE=1 with_lock renew ;;
install-agent) shift; install_agent "$@" ;;
remove-agent) remove_agent ;;
*) sed -n '2,25p' "$0"; exit 2 ;;
esac
