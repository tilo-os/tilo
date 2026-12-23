/// A long countdown, a pause and a finished timer share the same controls.
scenario "timers at different stages" -> Clocks {
    add_timer(clocks, "Slow roast", 45240)
    let rest = add_timer(clocks, "Stretch and take a walk outside", 600)
    pause_timer(rest)
    let tea = add_timer(clocks, "Tea", 300)
    ring_timer(tea)
    clocks
}
