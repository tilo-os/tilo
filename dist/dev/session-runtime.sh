# Sourced by the development sessions (dist/dev/nested-session.sh). A session keeps its sockets
# in a runtime directory of its own, which it clears at every start; a directory a device's
# daemon answers in is not the session's to clear.

# Whether a device's daemon answers inside the runtime directory `runtime`. A daemon that serves
# a named profile — another computer of the person's, which a walk starts beside this session —
# keeps its native endpoint at `tilo/profile-<hash>/native.sock`. That directory is the machine's,
# not the session's: the daemon stays up across the session, and a session started beside it that
# emptied the directory would take away the socket the daemon answers on.
#
# A daemon the session itself starts (`dist/dev/device-daemon.sh`) answers at `tilo/native.sock`
# after the session cleared the directory, so it never says the directory is kept.
machine_daemon_answers_in() {
    local runtime=$1 socket
    for socket in "$runtime"/tilo/profile-*/native.sock; do
        [[ -S $socket ]] && return 0
    done
    return 1
}
