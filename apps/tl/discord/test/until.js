// Waiting for what a test's fake server saw.
//
// The app's own waits are bounded: its voice gateway gives a connection CONNECT_MS (15 s) and a
// packet's discovery DISCOVERY_MS (5 s), and everything it does against the fakes here is local
// and takes milliseconds. A test's wait is therefore a hang detector, not a claim about how long
// the app may take: a behaviour that is wrong still fails, in words that name what never came.
//
// The detector counts the time the test's own loop ran, not wall-clock time. On this shared
// builder a compile can starve the JavaScript loop for a minute, and a wall-clock bound measured
// across a stall failed tests whose frames had already arrived (a poll that ran 130 s late read
// 130 s of nothing). A gap longer than a scheduled tick is the loop being away, not the app being
// slow, so only the running time is spent; what is left is a minute of the test actually looking.

export const HANG_MS = 60_000;
/// A tick longer than this is the loop having been away, not the poll's own wait.
const STARVED_MS = 10;

/// Wait until `check()` is true, or fail after `timeout` of the loop's own running time, naming
/// `what` never came.
export async function until(check, what, timeout = HANG_MS) {
  let left = timeout;
  for (;;) {
    if (check()) return;
    const before = Date.now();
    await new Promise((resolve) => setTimeout(resolve, 5));
    left -= Math.min(Date.now() - before, STARVED_MS);
    if (left <= 0) throw new Error(`waited for ${what}`);
  }
}
