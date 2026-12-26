#!/bin/bash
#
# Starts or continues an unattended evolution run, detached from the terminal. See usage() below,
# or run it with --help. For macOS and its bash 3.2.
#
# How the pieces fit:
#
#   evolution-runs/.night.lock     flock(2) on descriptor 9, which this script, the detached part
#                                  and the search all hold. The system drops it when the last of
#                                  them ends, however that happens, so it can never be stale. The
#                                  text in it only says who has it.
#   evolution-runs/.NAME.start/    the program and the settings of a run that has no manifest yet.
#                                  `start` wants to create the run's directory itself, so the
#                                  program is started from here, and moved (the same file, by
#                                  rename) into the directory as soon as the manifest is there.
#   evolution-runs/NAME/           the run. With a manifest it has been started, and only the
#                                  program that started it may go on with it.
#   evolution-runs/NAME.log        the log. Beside the run, because it is older than the run.
#
# Everything is in functions, called from the last line, so that bash has read the whole file
# before it does anything: editing this file cannot disturb a run in progress.

set -u
LC_ALL=C
export LC_ALL

DEFAULT_SEED=1
DEFAULT_GENERATIONS=150
DEFAULT_POPULATION=48
DEFAULT_JOBS=8
PROGRAM=gameofme-evolve

usage() {
    cat <<EOF
scripts/evolve-night.sh NAME [options]

Runs an evolution search in the background, then confirms its result. The run is the directory
evolution-runs/NAME. Call it again with the same NAME to go on after a crash, a stop or a reboot.

  --seed N          the seed of a new run                                       [$DEFAULT_SEED]
                    The same seed gives the same run: take another one for a second night.
  --population P    candidates per generation of a new run                      [$DEFAULT_POPULATION]
  --generations G   the generations the run has at the end                      [$DEFAULT_GENERATIONS]
  --jobs N          worker threads                                              [$DEFAULT_JOBS]
  --max-hours H     start no further generation after H hours of this call      [no limit]
                    The confirmation is then left to a later call.
  --on-battery      go on although the Mac is on battery
  --lid-closed      go on although the lid is closed
  --help

A run keeps its seed and population. Its generations are remembered for later calls, and can be
raised until it is confirmed. --jobs, --max-hours, --on-battery and --lid-closed hold for one call.

The first call builds the program and keeps a copy with the run; later calls use that copy, so
work in the repository does not affect the run. One run at a time.

NAME is made of letters, digits, _ and -, up to 64 of them, and starts with a letter or digit.

This script never runs the held-out test. That is a separate decision, made once.
EOF
}

die() {
    echo "error: $*" >&2
    exit 1
}

bad_usage() {
    echo "error: $*; see --help" >&2
    exit 2
}

# --- Arguments ---------------------------------------------------------------------------------

# whole FLAG TEXT LEAST MOST
whole() {
    case $2 in
        '' | *[!0-9]* | 0?*) bad_usage "$1: '$2' is not a whole number" ;;
    esac
    # Longer numbers do not fit the comparison.
    if [ ${#2} -gt 18 ] || [ "$2" -lt "$3" ] || [ "$2" -gt "$4" ]; then
        bad_usage "$1 is $2; it must be from $3 to $4"
    fi
}

parse_args() {
    NAME='' SEED='' POPULATION='' GENERATIONS='' JOBS='' MAX_HOURS=''
    ON_BATTERY=no LID_CLOSED=no
    local flag value arg
    for arg in "$@"; do
        if [ "$arg" = --help ]; then
            usage
            exit 0
        fi
    done
    while [ $# -gt 0 ]; do
        case $1 in
            --on-battery) ON_BATTERY=yes; shift; continue ;;
            --lid-closed) LID_CLOSED=yes; shift; continue ;;
            --*=*) flag=${1%%=*} value=${1#*=}; shift ;;
            --seed | --population | --generations | --jobs | --max-hours)
                [ $# -ge 2 ] || bad_usage "$1 needs a value"
                flag=$1 value=$2; shift 2 ;;
            -*) bad_usage "unknown option '$1'" ;;
            *)
                [ -z "$NAME" ] || bad_usage "one NAME only, but there are '$NAME' and '$1'"
                [ -n "$1" ] || bad_usage "NAME is empty"
                NAME=$1; shift; continue ;;
        esac
        case $flag in
            --seed) whole "$flag" "$value" 0 999999999999999999; SEED=$value ;;
            --population) whole "$flag" "$value" 1 10000; POPULATION=$value ;;
            --generations) whole "$flag" "$value" 1 9999; GENERATIONS=$value ;;
            --jobs) whole "$flag" "$value" 1 256; JOBS=$value ;;
            --max-hours)
                [[ $value =~ ^[0-9]{1,4}(\.[0-9]{1,6})?$ && $value =~ [1-9] ]] ||
                    bad_usage "--max-hours: '$value' is not a number of hours above 0, like 7 or 7.5"
                MAX_HOURS=$value ;;
            *) bad_usage "unknown option '$flag'" ;;
        esac
    done
    [ -n "$NAME" ] || bad_usage "no NAME given"
    case $NAME in
        *[!A-Za-z0-9_-]* | [_-]*)
            bad_usage "NAME '$NAME' may have letters, digits, _ and -, and starts with a letter or digit" ;;
    esac
    [ ${#NAME} -le 64 ] || bad_usage "NAME is longer than 64 characters"
    JOBS=${JOBS:-$DEFAULT_JOBS}
}

# --- What is on disk ---------------------------------------------------------------------------

# setting FILE KEY: a line `KEY number` of a settings file, or nothing.
setting() {
    [ -f "$1" ] && sed -n "s/^$2 \([0-9][0-9]*\)\$/\1/p" "$1" | head -n 1
}

# top_level KEY: a number at the top level of the JSON on stdin, which the program indents by two.
top_level() {
    sed -n "s/^  \"$1\": \([0-9.eE+-]*\),\{0,1\}\$/\1/p" | head -n 1
}

save_settings() { # FILE
    printf 'seed %s\npopulation %s\ngenerations %s\n' "$SEED" "$POPULATION" "$GENERATIONS" \
        >"$1.new" && mv -f "$1.new" "$1" || die "cannot write $1"
}

generations_done() {
    local count=0 file
    for file in "$RUN"/generations/[0-9][0-9][0-9][0-9].json; do
        [ -f "$file" ] && count=$((count + 1))
    done
    echo $count
}

# The program that started the run: in the run, or not moved there yet.
find_program() {
    if [ -s "$RUN/$PROGRAM" ]; then
        echo "$RUN/$PROGRAM"
    elif [ -s "$START/$PROGRAM" ]; then
        echo "$START/$PROGRAM"
    fi
}

# Moves the program and the settings into a run that has a manifest. Safe to repeat.
adopt() {
    [ -d "$START" ] || return 0
    local file
    for file in $PROGRAM settings; do
        if [ -e "$START/$file" ] && [ ! -e "$RUN/$file" ]; then
            mv -n "$START/$file" "$RUN/$file" || return 1
        fi
    done
    rm -f "$START/$PROGRAM.new" "$START/settings.new"
    rmdir "$START"
}

# Whether the run's directory is what a `start` leaves that was killed before the manifest: only
# an empty `generations` and temporary files. The program has the same test.
is_unfinished_start() {
    local file
    for file in "$RUN"/* "$RUN"/.[!.]*; do
        case ${file##*/} in
            '*' | '.[!.]*' | .tmp-*) ;;
            generations) [ -z "$(ls -A "$file")" ] || return 1 ;;
            *) return 1 ;;
        esac
    done
}

confirmed_cells() { grep -c '"confirmed": true' "$RUN/confirm.json"; }

# Whether elites/ has a file for every confirmed cell.
elites_complete() {
    local count=0 file
    for file in "$RUN"/elites/*.toml; do
        [ -f "$file" ] && count=$((count + 1))
    done
    [ "$count" -ge "$(confirmed_cells)" ]
}

# --- The summary -------------------------------------------------------------------------------

# summary FAILURE: a few lines about the run as it is on disk.
summary() {
    local failure=$1 program shown panicked quality
    echo
    echo "==== $NAME: summary, $(date '+%Y-%m-%d %H:%M:%S') ===="
    program=$(find_program)
    if [ ! -f "$RUN/manifest.json" ]; then
        echo "generations:  none, the run has not been created"
    elif [ -n "$program" ] && shown=$("$program" show "$RUN"); then
        quality=$(echo "$shown" | top_level sum_of_qualities)
        echo "generations:  $(echo "$shown" | top_level generations) of $GENERATIONS"
        echo "cells filled: $(echo "$shown" | top_level cells_filled) of $(echo "$shown" | top_level cells)"
        printf 'qualities:    %.3f in all\n' "${quality:-0}"
    else
        echo "generations:  $(generations_done) of $GENERATIONS; the run could not be read"
        failure=${failure:-"the run could not be read"}
    fi
    if [ -f "$RUN/confirm.json" ]; then
        echo "confirmed:    $(confirmed_cells) of $(grep -cE '"confirmed": (true|false)' "$RUN/confirm.json") occupied cells"
        if [ "$(confirmed_cells)" -gt 0 ]; then
            echo "elites:       $RUN/elites/"
        else
            echo "elites:       none confirmed; see $RUN/confirm.json"
        fi
    else
        echo "confirmed:    not run yet"
        echo "elites:       not written before the confirmation"
    fi
    panicked=$(cat "$RUN"/generations/*.json 2>/dev/null | grep -c '"outcome": "panicked"')
    if [ "$panicked" -gt 0 ]; then
        echo "WARNING:      $panicked candidates panicked, a bug in the simulation; look for WARNING in the log"
    fi
    echo "failure:      ${failure:-none}"
    if [ -f "$RUN/confirm.json" ]; then
        echo "The held-out test was NOT run. It can be run once ever, for one run: decide that separately."
    fi
}

# --- The detached part -------------------------------------------------------------------------

note() { echo "[$(date '+%Y-%m-%d %H:%M:%S')] $*"; }

finish() { # CODE FAILURE
    trap '' TERM INT
    summary "$2"
    if [ "$1" -ne 0 ]; then
        echo "To go on:     $AGAIN"
    fi
    exit "$1"
}

on_stop() {
    trap '' TERM INT
    [ -z "$CHILD" ] || kill -TERM "$CHILD" 2>/dev/null
    kill -TERM -- "-$WORKER" 2>/dev/null
    wait
    note "stopped by a signal; what was in progress is lost, the rest is kept"
    finish 143 "stopped by a signal"
}

# Runs the program in the background, so that a signal to this shell is handled at once.
launch() {
    note "$*"
    caffeinate -i "$@" &
    CHILD=$!
}

# The search and the confirmation. A process group of its own, with the log as output.
night() {
    local limits code program
    set +m
    trap '' HUP
    CHILD=''
    WORKER=$(exec sh -c 'echo $PPID')
    trap on_stop TERM INT
    echo "running $NAME $WORKER" >"$LOCK"

    if [ ! -f "$RUN/confirm.json" ]; then
        limits=(--generations "$GENERATIONS" --jobs "$JOBS")
        [ -z "$MAX_HOURS" ] || limits+=(--max-hours "$MAX_HOURS")
        if [ "$MODE" = start ]; then
            launch "$START/$PROGRAM" start "$RUN" --seed "$SEED" --population "$POPULATION" "${limits[@]}"
            while [ ! -f "$RUN/manifest.json" ] && kill -0 "$CHILD" 2>/dev/null; do
                sleep 0.2
            done
            if [ -f "$RUN/manifest.json" ]; then
                adopt || note "WARNING: could not move the program into the run; the next call tries again"
            fi
        else
            launch "$RUN/$PROGRAM" resume "$RUN" "${limits[@]}"
        fi
        wait "$CHILD"
        code=$?
        CHILD=''
        case $code in
            0) ;;
            3) note "stopped by --max-hours, so nothing was confirmed"; finish 3 "" ;;
            *) finish 1 "the search ended with exit code $code; its message is above" ;;
        esac
    fi

    program=$(find_program)
    launch "$program" confirm "$RUN" --jobs "$JOBS"
    wait "$CHILD"
    code=$?
    CHILD=''
    [ $code -eq 0 ] || finish 1 "confirm ended with exit code $code; its message is above"
    finish 0 ""
}

# --- The part in the terminal ------------------------------------------------------------------

take_lock() {
    local state='' name='' pid=''
    exec 9>>"$LOCK" || die "cannot write $LOCK"
    perl -MFcntl=:flock -e 'open(my $f, ">>&=", 9) or exit 2; exit(flock($f, LOCK_EX | LOCK_NB) ? 0 : 1)'
    case $? in
        0) echo "preparing $NAME $$" >"$LOCK"; return ;;
        1) ;;
        *) die "cannot lock $LOCK" ;;
    esac
    read -r state name pid <"$LOCK"
    echo "error: a night run is already in progress, and only one can be: ${name:-unknown} (pid ${pid:-unknown})" >&2
    if [ "$state" = running ]; then
        echo "  watch: tail -f $(printf %q "$RUNS/$name.log")" >&2
        echo "  stop:  kill -- -$pid" >&2
    else
        echo "  It is being prepared in another terminal." >&2
    fi
    exit 1
}

# Refuses what would end the run early, unless it was asked for.
check_power() {
    local refuse=no
    if ioreg -r -k AppleClamshellState -d 4 | grep -q '"AppleClamshellState" = Yes'; then
        echo "WARNING: the lid is closed. The Mac will sleep, and the run with it." >&2
        [ "$LID_CLOSED" = yes ] || { refuse=yes; echo "  Open it, or add --lid-closed if this Mac stays awake with an external display." >&2; }
    fi
    if pmset -g batt | grep -q "'Battery Power'"; then
        echo "WARNING: the Mac is on battery: $(pmset -g batt | grep -Eo '[0-9]+%' | head -n 1). A night run takes 6 to 8 hours of full load." >&2
        [ "$ON_BATTERY" = yes ] || { refuse=yes; echo "  Connect the charger, or add --on-battery." >&2; }
    fi
    [ $refuse = no ] || die "nothing was started"
}

prepare_start() {
    local file
    if [ -e "$RUN" ] || [ -L "$RUN" ]; then
        if [ -L "$RUN" ] || [ ! -d "$RUN" ] || ! is_unfinished_start; then
            die "$RUN is there but is not a run: it has no manifest.json. Take another NAME"
        fi
        echo "Clearing an empty run whose start was cut short."
        rm -f "$RUN"/.tmp-*
        if [ -d "$RUN/generations" ]; then
            rmdir "$RUN/generations" || die "cannot clear $RUN"
        fi
        rmdir "$RUN" || die "cannot clear $RUN"
    fi
    file=$START/settings
    if [ -f "$file" ]; then
        echo "An earlier call did not get as far as creating the run; its settings hold where none are given."
    fi
    SEED=${SEED:-$(setting "$file" seed)}
    SEED=${SEED:-$DEFAULT_SEED}
    POPULATION=${POPULATION:-$(setting "$file" population)}
    POPULATION=${POPULATION:-$DEFAULT_POPULATION}
    GENERATIONS=${GENERATIONS:-$(setting "$file" generations)}
    GENERATIONS=${GENERATIONS:-$DEFAULT_GENERATIONS}
    mkdir -p "$START" || die "cannot create $START"
    save_settings "$file"

    echo "Building the program."
    # Without the lock, which a compiler daemon could keep.
    (cd "$REPO" && exec cargo build --release --locked --target-dir "$REPO/target" \
        -p gameofme-runner --bin $PROGRAM) 9>&- || die "the build failed; nothing was started"
    # sync: the copy must be on the disk before the run that depends on it.
    cp "$REPO/target/release/$PROGRAM" "$START/$PROGRAM.new" && sync &&
        mv -f "$START/$PROGRAM.new" "$START/$PROGRAM" || die "cannot copy the program to $START"
}

prepare_resume() {
    local seed population finished recorded
    adopt || die "cannot move the program from $START into $RUN"
    [ -s "$RUN/$PROGRAM" ] || die "$RUN has no $PROGRAM: it was not started by this script, or the copy is lost.
  Only the build that started a run can go on with it, so this script does not make a new one"
    seed=$(top_level seed <"$RUN/manifest.json")
    population=$(top_level population <"$RUN/manifest.json")
    if [ -z "$seed" ] || [ -z "$population" ]; then
        die "cannot read the seed and population in $RUN/manifest.json"
    fi
    [ "${SEED:-$seed}" = "$seed" ] || die "the run has seed $seed, which cannot change; leave out --seed or take another NAME"
    [ "${POPULATION:-$population}" = "$population" ] ||
        die "the run has population $population, which cannot change; leave out --population or take another NAME"
    SEED=$seed POPULATION=$population
    recorded=$(setting "$RUN/settings" generations)
    GENERATIONS=${GENERATIONS:-${recorded:-$DEFAULT_GENERATIONS}}
    finished=$(generations_done)
    [ "$finished" -le "$GENERATIONS" ] ||
        die "the run already has $finished generations, more than $GENERATIONS; the number can only grow"
    [ "$GENERATIONS" = "$recorded" ] || save_settings "$RUN/settings"
    echo "Going on with the run, which has $finished generations, with its own copy of the program."
}

main() {
    local tool pid
    parse_args "$@"
    REPO=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P) || die "cannot find the repository"
    [ -f "$REPO/crates/runner/Cargo.toml" ] || die "$REPO is not the gameofme repository"
    for tool in caffeinate perl ioreg pmset; do
        command -v $tool >/dev/null || die "$tool is missing; this script is for macOS"
    done
    RUNS=$REPO/evolution-runs
    RUN=$RUNS/$NAME
    START=$RUNS/.$NAME.start
    LOG=$RUNS/$NAME.log
    LOCK=$RUNS/.night.lock
    AGAIN="$(printf %q "$REPO/scripts/evolve-night.sh") $NAME"

    mkdir -p "$RUNS" || die "cannot create $RUNS"
    take_lock
    if [ -f "$RUN/confirm.json" ]; then
        if elites_complete; then
            GENERATIONS=$(generations_done)
            echo "$NAME is finished: $RUN/confirm.json exists, so there is nothing to do."
            echo "It gets no more generations. To search further, take another NAME and another --seed."
            summary ""
            exit 0
        fi
        echo "$RUN/confirm.json exists, but files in elites/ are missing; only those will be written."
        GENERATIONS=''
    fi
    check_power
    if [ -f "$RUN/manifest.json" ]; then
        MODE=resume
        prepare_resume
    else
        MODE=start
        prepare_start
    fi

    {
        echo
        note "evolve-night: $MODE $NAME, seed $SEED, $GENERATIONS generations of $POPULATION, $JOBS jobs, max hours ${MAX_HOURS:-none}"
    } >>"$LOG" || die "cannot write $LOG"
    # Job control gives the background part a process group of its own.
    set -m
    night </dev/null >>"$LOG" 2>&1 &
    pid=$!
    set +m

    echo
    echo "$NAME: seed $SEED, $GENERATIONS generations of $POPULATION, $JOBS jobs, max hours ${MAX_HOURS:-none}"
    echo "  pid:      $pid"
    echo "  watch:    tail -f $(printf %q "$LOG")"
    echo "  stop:     kill -- -$pid"
    echo "  go on:    $AGAIN"
    echo "This window can be closed. KEEP THE LID OPEN and the charger connected: with the lid closed"
    echo "the Mac sleeps. The log ends with a summary. The held-out test is not part of this."

    # What fails at once is said here and not only in the log.
    sleep 2
    if ! kill -0 "$pid" 2>/dev/null; then
        wait "$pid"
        tool=$?
        echo
        echo "It has ended already, with exit code $tool. The end of the log:"
        tail -n 14 "$LOG"
        exit $tool
    fi
}

main "$@"; exit
