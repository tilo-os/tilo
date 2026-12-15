//! One connection that asks and answers: both ends of a local socket call the providers the
//! other end serves, over the line wire, through one router. Each end is a [`LineClient`] of the
//! other's providers and answers its own through the dispatcher whoever opened it hands in
//! ([`Link::answering`]), so a call either way is the same frame an app's connection carries,
//! admitted the same way. Serving a whole connection as one provider is `tilo-action-line-serve`'s.
//!
//! Open descriptors travel on the same connection ([`Link::hand`]): each end numbers what it hands
//! in order from zero, the descriptors ride with the bytes written after them, and a frame names
//! one by its number, which the other end takes ([`Link::take`]) by the time it reads that frame.
//!
//! A [`Relink`] keeps one end's link standing across the other end's restarts: it dials again
//! while its callers keep what they last read and can show that they are reconnecting
//! ([`LinkStatus`]). A call that was on its way when a link dropped is answered with a refusal
//! its caller sees, or, when the caller says it may run twice ([`Again::Once`]), asked once more on
//! the next link: never lost, and never waiting for a link that does not come.

use std::collections::VecDeque;
use std::io::{self, IoSlice, IoSliceMut, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd as _, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::Duration;

use crate::LineClient;
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags,
};
use tilo_actions::outcome::{ActionOutput, InvocationId};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, Completer, MAX_REMOTE_ACTION_FRAME_BYTES, Pending,
    ReceiptStatus, RemoteActionFrame, RemoteActionMessage, Serve, UpdateMark, pending, refuse,
};
use tilo_lock::{MutexRecover as _, RwLockRecover as _};

/// Descriptors one write carries: far below the kernel's `SCM_MAX_FD` (253) and within the
/// control buffer every read takes.
const BATCH: usize = 64;

/// The most descriptors an end holds that no call took yet; one past them is closed as it comes,
/// and only the call that names it fails.
pub const MAX_HANDED: usize = 256;

/// What answers the frames the other end asks on a link: the provider each is asked of, and the
/// caller it is asked as, decided per frame.
pub type Tree<H> =
    Box<dyn FnMut(&RemoteActionFrame) -> Result<(H, Caller), ActionCallError> + Send>;

/// What answers each frame the other end asks on a link served whole ([`Link::answering`]): the
/// message that answers it, once it does.
pub type Answers = Arc<dyn Fn(RemoteActionFrame) -> Pending<RemoteActionMessage> + Send + Sync>;

/// One end of a connection that asks and answers ([`self`]). Cheap to clone: every clone is the
/// same end, and the connection closes once [`Link::end`] is called or the other end leaves.
#[derive(Clone)]
pub struct Link(Arc<Inner>);

struct Inner {
    client: LineClient,
    outbound: Arc<Outbound>,
    received: Arc<Mutex<Received>>,
    ended: Arc<Ended>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let _ = self.outbound.socket.shutdown(std::net::Shutdown::Both);
    }
}

/// Why the link ended, once it did, and who waits for it.
#[derive(Default)]
struct Ended {
    why: Mutex<Option<String>>,
    waiting: Mutex<Vec<Completer<String>>>,
}

impl Ended {
    /// Make the loss visible now. The reader wakes these waiters after
    /// disconnecting the queues their continuations may themselves wait on.
    fn mark(&self, why: &str) -> Vec<Completer<String>> {
        {
            let mut held = self.why.lock_recover();
            if held.is_some() {
                return Vec::new();
            }
            *held = Some(why.to_owned());
        }
        std::mem::take(&mut *self.waiting.lock_recover())
    }
}

struct Outbound {
    socket: UnixStream,
    queue: Mutex<Queue>,
}

#[derive(Default)]
struct Queue {
    fds: VecDeque<OwnedFd>,
    next: u32,
}

#[derive(Default)]
struct Received {
    next: u32,
    held: std::collections::BTreeMap<u32, OwnedFd>,
}

/// The calls one end of a link took ([`Link::open`]): who made each, so a look at it or its stop
/// is answered as that caller, and which still run, cancelled once the link ends.
struct Calls<H> {
    made: Mutex<std::collections::HashMap<InvocationId, (H, Caller)>>,
    order: Mutex<VecDeque<InvocationId>>,
    running: Mutex<std::collections::HashSet<InvocationId>>,
    serve: Serve,
}

impl<H> Calls<H> {
    fn new(serve: Serve) -> Self {
        Self {
            made: Mutex::default(),
            order: Mutex::default(),
            running: Mutex::default(),
            serve,
        }
    }
}

/// How many calls one end of a link remembers taking: a look at one further behind is answered
/// as a call it knows nothing of.
const CALLS_KEPT: usize = 1024;

impl<H: ActionProvider + Clone + Send + Sync + 'static> Calls<H> {
    fn answer(
        self: &Arc<Self>,
        tree: &Mutex<Tree<H>>,
        frame: RemoteActionFrame,
    ) -> Pending<RemoteActionMessage> {
        let followed = match &frame.message {
            RemoteActionMessage::Observe { invocation, .. }
            | RemoteActionMessage::Cancel { invocation } => Some(*invocation),
            _ => None,
        };
        let served = match followed {
            Some(invocation) => self
                .made
                .lock_recover()
                .get(&invocation)
                .cloned()
                .ok_or(ActionCallError::UnknownInvocation),
            None => (tree.lock_recover())(&frame),
        };
        let (provider, caller) = match served {
            Ok(served) => served,
            Err(refusal) => return refused(&frame.message, refusal),
        };
        let invoked = match &frame.message {
            RemoteActionMessage::Invoke(request) => Some(request.invocation),
            _ => None,
        };
        if let Some(invocation) = invoked {
            self.took(invocation, (provider.clone(), caller.clone()));
        }
        let message = frame.message;
        let unanswered = refuse(&message, ActionCallError::Unanswered);
        let asking: Arc<dyn ActionProvider + Send + Sync> = Arc::new(provider);
        let Some(answer) = (self.serve)(&asking, &caller, message) else {
            return match unanswered {
                Some(unanswered) => Pending::ready(unanswered),
                None => pending().1,
            };
        };
        let Some(invocation) = invoked else {
            return answer;
        };
        let calls = Arc::clone(self);
        answer.map(move |answer| {
            if let RemoteActionMessage::Receipt(receipt) = &answer
                && receipt.status.is_terminal()
            {
                calls.running.lock_recover().remove(&invocation);
            }
            answer
        })
    }

    fn took(&self, invocation: InvocationId, served: (H, Caller)) {
        self.running.lock_recover().insert(invocation);
        if self
            .made
            .lock_recover()
            .insert(invocation, served)
            .is_some()
        {
            return;
        }
        let mut order = self.order.lock_recover();
        order.push_back(invocation);
        while order.len() > CALLS_KEPT {
            if let Some(oldest) = order.pop_front() {
                self.made.lock_recover().remove(&oldest);
                self.running.lock_recover().remove(&oldest);
            }
        }
    }

    /// The link ended: each call still running is cancelled, as the caller that made it.
    fn cancel_running(&self) {
        let running: Vec<InvocationId> = self.running.lock_recover().drain().collect();
        for invocation in running {
            let made = self.made.lock_recover().get(&invocation).cloned();
            if let Some((provider, caller)) = made {
                let _cancelling = provider.cancel(&caller, &invocation);
            }
        }
    }
}

/// `message` refused with `refusal`, or never answered when it asks nothing.
fn refused(
    message: &RemoteActionMessage,
    refusal: ActionCallError,
) -> Pending<RemoteActionMessage> {
    match refuse(message, refusal) {
        Some(answer) => Pending::ready(answer),
        None => pending().1,
    }
}

impl Link {
    /// Open `stream` as one end of a link: its frames that ask are answered as `tree` decides,
    /// each as its answer comes, so a call that takes long holds up no frame after it, and
    /// [`Self::client`] asks the other end. A look at a call or its stop is answered as the caller
    /// that made it, and a call still running when the link ends is cancelled.
    ///
    /// # Errors
    /// The stream cannot be cloned, or no thread could be started to carry it.
    pub fn open<H: ActionProvider + Clone + Send + Sync + 'static>(
        stream: UnixStream,
        tree: Tree<H>,
        serve: Serve,
    ) -> io::Result<Self> {
        let calls = Arc::new(Calls::<H>::new(serve));
        let ended = Arc::clone(&calls);
        let tree = Mutex::new(tree);
        Self::answering(
            stream,
            Arc::new(move |frame: RemoteActionFrame| calls.answer(&tree, frame)),
            Box::new(move || ended.cancel_running()),
        )
    }

    /// Open `stream` as one end of a link whose frames that ask are each answered by `answers`,
    /// which decides itself who asks and what answers: the end that serves the other one whole
    /// rather than as providers. `ended` is told once the link ended, after the last frame.
    ///
    /// # Errors
    /// The stream cannot be cloned, or no thread could be started to carry it.
    pub fn answering(
        stream: UnixStream,
        answers: Answers,
        ended: Box<dyn FnOnce() + Send>,
    ) -> io::Result<Self> {
        Self::serving(stream, move |lines, writer| {
            let outbound = Arc::clone(&writer.outbound);
            let mut lines = io::BufReader::new(lines);
            let mut line = Vec::new();
            loop {
                line.clear();
                match io::BufRead::read_until(&mut lines, b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let bytes = line.strip_suffix(b"\n").unwrap_or(&line);
                let frame = match RemoteActionFrame::decode(bytes) {
                    Ok(frame) => frame,
                    Err(error) => {
                        write_answer(
                            &outbound,
                            crate::line_refusal("parse_error", &error.to_string()),
                        );
                        continue;
                    }
                };
                let outbound = Arc::clone(&outbound);
                // An answer too large for a frame refuses its own request: a bare refusal line
                // would read at the other end as the link refused, ending every ask on it.
                let too_large = tilo_actions::remote::refuse(
                    &frame.message,
                    ActionCallError::Unavailable {
                        reason: "the answer is larger than a frame of the link carries".to_owned(),
                    },
                );
                answers(frame).then(move |answer| {
                    if let Some(answer) = answer {
                        write_answer(&outbound, answer_line(answer, too_large));
                    }
                });
            }
            ended();
        })
    }

    fn serving(
        stream: UnixStream,
        serve: impl FnOnce(Lines, Writer) + Send + 'static,
    ) -> io::Result<Self> {
        stream.set_nonblocking(false)?;
        let outbound = Arc::new(Outbound {
            socket: stream.try_clone()?,
            queue: Mutex::default(),
        });
        let received = Arc::new(Mutex::new(Received::default()));
        let ended = Arc::new(Ended::default());
        let (to_client, client_lines) = channel::<Vec<u8>>();
        let (to_serve, serve_lines) = channel::<Vec<u8>>();
        let client =
            LineClient::over(Lines::new(client_lines), Writer::new(Arc::clone(&outbound)))?;
        let writer = Writer::new(Arc::clone(&outbound));
        std::thread::Builder::new()
            .name("tilo-link-serve".into())
            .spawn(move || serve(Lines::new(serve_lines), writer))?;
        let routed = (Arc::clone(&received), Arc::clone(&ended));
        let reading = stream;
        let shut = outbound.socket.try_clone()?;
        std::thread::Builder::new()
            .name("tilo-link-route".into())
            .spawn(move || {
                let why = route(&reading, &routed.0, &to_client, &to_serve);
                // An interrupted call can wake the desktop immediately. Mark
                // its link as ended before waking either side, even if the
                // thread that dials the next link has not run yet.
                let waiting = routed.1.mark(&why);
                drop((to_client, to_serve));
                let _ = shut.shutdown(std::net::Shutdown::Both);
                for waiter in waiting {
                    waiter.complete(why.clone());
                }
            })?;
        Ok(Self(Arc::new(Inner {
            client,
            outbound,
            received,
            ended,
        })))
    }

    /// The other end's providers, as one provider: every call asked here is answered there.
    #[must_use]
    pub fn client(&self) -> &LineClient {
        &self.0.client
    }

    /// Hand the other end `fd` with the next write on the link: the number it knows it by, which
    /// a frame written after this names.
    ///
    /// # Errors
    /// The link's numbers are spent.
    pub fn hand(&self, fd: OwnedFd) -> io::Result<u32> {
        let mut queue = self.0.outbound.queue.lock_recover();
        let number = queue.next;
        let Some(next) = number.checked_add(1) else {
            drop(queue);
            return Err(io::Error::other("this link's descriptor numbers are spent"));
        };
        queue.next = next;
        queue.fds.push_back(fd);
        drop(queue);
        Ok(number)
    }

    /// The descriptor the other end handed as `number`, taken: `None` once it was taken, or for
    /// one it never handed.
    #[must_use]
    pub fn take(&self, number: u32) -> Option<OwnedFd> {
        self.0.received.lock_recover().held.remove(&number)
    }

    /// End the link: both ends hear it.
    pub fn end(&self) {
        let _ = self.0.outbound.socket.shutdown(std::net::Shutdown::Both);
    }

    /// Why the link ended, once it did.
    #[must_use]
    pub fn ended(&self) -> Option<String> {
        self.0.ended.why.lock_recover().clone()
    }

    /// Resolves with why the link ended, once it did.
    #[must_use]
    pub fn closed(&self) -> Pending<String> {
        let (told, closed) = pending();
        let held = self.0.ended.why.lock_recover();
        if let Some(why) = held.clone() {
            drop(held);
            told.complete(why);
        } else {
            self.0.ended.waiting.lock_recover().push(told);
            drop(held);
        }
        closed
    }

    /// Whether `self` and `other` are the same end of the same link.
    #[must_use]
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Invoke `request` on the other end as its caller there, asked in `workspace` (none: the
    /// other end's own), and wait for its output. Dropping the answer before it comes cancels the
    /// call on the other end.
    pub fn call(
        &self,
        workspace: Option<String>,
        mut request: tilo_actions::remote::InvokeRequest,
    ) -> impl Future<Output = Result<ActionOutput, ActionCallError>> + Send + 'static {
        // Held at the other end while it runs, beside the calls after it, rather than in front
        // of them.
        request.wait_ms = request
            .wait_ms
            .or_else(|| u32::try_from(tilo_actions::remote::MAX_REMOTE_WAIT.as_millis()).ok());
        call(self.0.client.clone(), workspace, request)
    }
}

/// [`Link::call`] on `client`.
async fn call(
    client: LineClient,
    workspace: Option<String>,
    request: tilo_actions::remote::InvokeRequest,
) -> Result<ActionOutput, ActionCallError> {
    // The other end knows who asks by the link; only the workspace goes with the call.
    let caller = workspace.map_or_else(Caller::local_system, |workspace| {
        Caller::local_system().in_workspace(workspace)
    });
    let mut asked = Asked {
        client: client.clone(),
        caller: caller.clone(),
        invocation: request.invocation,
        open: true,
    };
    let receipt = client
        .invoke(&caller, request)
        .await
        .unwrap_or(Err(ActionCallError::Unanswered))?;
    let mut status = receipt.status;
    let mut seen = UpdateMark::Accepted;
    loop {
        match status {
            ReceiptStatus::Completed { output } => {
                asked.open = false;
                return Ok(output);
            }
            ReceiptStatus::Rejected { error } => {
                asked.open = false;
                return Err(error);
            }
            ReceiptStatus::Failed { error } => {
                asked.open = false;
                return Err(ActionCallError::Refused {
                    reason: error.message,
                });
            }
            ReceiptStatus::Cancelled { message } => {
                asked.open = false;
                return Err(ActionCallError::Refused {
                    reason: message.unwrap_or_else(|| "the call was cancelled".to_owned()),
                });
            }
            ReceiptStatus::Accepted => {}
        }
        let wait_ms = u32::try_from(tilo_actions::remote::MAX_REMOTE_WAIT.as_millis()).ok();
        let state = client
            .looked(&caller, asked.invocation, wait_ms.map(|wait| (wait, seen)))
            .await
            .unwrap_or(Err(ActionCallError::Unanswered))?;
        let Some(state) = state else {
            asked.open = false;
            return Err(ActionCallError::UnknownInvocation);
        };
        seen = UpdateMark::of(&state.update);
        status = state.receipt().status;
    }
}

/// A call still on its way: dropped before its answer came, it is cancelled on the other end.
struct Asked {
    client: LineClient,
    caller: Caller,
    invocation: InvocationId,
    open: bool,
}

impl Drop for Asked {
    fn drop(&mut self) {
        if self.open {
            drop(self.client.cancel(&self.caller, &self.invocation));
        }
    }
}

/// Read the link until it ends, keeping each descriptor the other end handed and passing each
/// line to the side it is for: a frame that asks to the side that answers, every other line to
/// the side that asked. What it answers is why the link ended.
fn route(
    socket: &UnixStream,
    received: &Mutex<Received>,
    to_client: &Sender<Vec<u8>>,
    to_serve: &Sender<Vec<u8>>,
) -> String {
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut line: Vec<u8> = Vec::new();
    // The bytes still owed to an API request's body, which go to the side that answers it.
    let mut body = 0_usize;
    loop {
        let read = match receive(socket, received, &mut buffer) {
            Ok(0) => return "the link closed".to_owned(),
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return format!("the link failed: {error}"),
        };
        let mut bytes = buffer.get(..read).unwrap_or_default();
        while !bytes.is_empty() {
            if body > 0 {
                let (owed, rest) = bytes.split_at(body.min(bytes.len()));
                body = body.saturating_sub(owed.len());
                if to_serve.send(owed.to_vec()).is_err() {
                    return "the link's answering side stopped".to_owned();
                }
                bytes = rest;
                continue;
            }
            let Some(end) = bytes.iter().position(|byte| *byte == b'\n') else {
                line.extend_from_slice(bytes);
                if line.len() > MAX_REMOTE_ACTION_FRAME_BYTES.saturating_add(1) {
                    return "the other end sent a line longer than any frame".to_owned();
                }
                break;
            };
            let (head, rest) = bytes.split_at(end);
            line.extend_from_slice(head);
            bytes = rest.get(1..).unwrap_or_default();
            let whole = std::mem::take(&mut line);
            // A line that carries nothing carries descriptors past one write's batch.
            if whole.is_empty() {
                continue;
            }
            let (to, owed) = side(&whole);
            body = owed;
            let mut whole = whole;
            whole.push(b'\n');
            let sent = if to == Side::Serve {
                to_serve.send(whole).is_ok()
            } else {
                to_client.send(whole).is_ok()
            };
            if !sent {
                return "a side of the link stopped".to_owned();
            }
        }
    }
}

#[derive(PartialEq, Eq)]
enum Side {
    Serve,
    Client,
}

/// Which side `line` is for, and how many bytes of body follow it there.
fn side(line: &[u8]) -> (Side, usize) {
    let Ok(frame) = RemoteActionFrame::decode(line) else {
        // A line that is no frame refuses what the asking side sent.
        return (Side::Client, 0);
    };
    let body = match &frame.message {
        RemoteActionMessage::ApiRequest { request, .. } => {
            usize::try_from(request.body).unwrap_or(usize::MAX)
        }
        RemoteActionMessage::WebRequest { request, .. } => {
            usize::try_from(request.body).unwrap_or(usize::MAX)
        }
        _ => 0,
    };
    if frame.message.is_request() || refuse(&frame.message, ActionCallError::Unanswered).is_some() {
        (Side::Serve, body)
    } else {
        (Side::Client, 0)
    }
}

/// Read what the link carries into `buffer`, keeping the descriptors that came with it.
fn receive(
    socket: &UnixStream,
    received: &Mutex<Received>,
    buffer: &mut [u8],
) -> io::Result<usize> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(BATCH))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let flags = RecvFlags::CMSG_CLOEXEC;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let flags = RecvFlags::empty();
    let read = rustix::net::recvmsg(socket, &mut [IoSliceMut::new(buffer)], &mut control, flags)?;
    let mut fds = Vec::new();
    for message in control.drain() {
        if let RecvAncillaryMessage::ScmRights(rights) = message {
            fds.extend(rights);
        }
    }
    if read.flags.contains(ReturnFlags::CTRUNC) {
        // The kernel closed descriptors it could not deliver: the numbering no longer matches.
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the other end's descriptors were cut short",
        ));
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    for fd in &fds {
        rustix::io::fcntl_setfd(fd, rustix::io::FdFlags::CLOEXEC)?;
    }
    let mut held = received.lock_recover();
    for fd in fds {
        let number = held.next;
        held.next = number.checked_add(1).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "the other end handed more descriptors than a link numbers",
            )
        })?;
        if held.held.len() < MAX_HANDED {
            held.held.insert(number, fd);
        }
    }
    drop(held);
    Ok(read.bytes)
}

/// One side's writes: what it writes is kept until it flushes, then written whole, with the
/// descriptors handed before it, so the two sides' lines never interleave.
struct Writer {
    outbound: Arc<Outbound>,
    pending: Vec<u8>,
}

impl Writer {
    const fn new(outbound: Arc<Outbound>) -> Self {
        Self {
            outbound,
            pending: Vec::new(),
        }
    }
}

impl Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.pending.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let bytes = std::mem::take(&mut self.pending);
        let mut queue = self.outbound.queue.lock_recover();
        // Descriptors past one batch ride on lines of their own, which carry nothing else.
        while queue.fds.len() > BATCH {
            send_all(&self.outbound.socket, b"\n", &mut queue.fds)?;
        }
        send_all(&self.outbound.socket, &bytes, &mut queue.fds)
    }
}

/// Write `line`, an answer, whole on the link, with the descriptors handed before it.
/// The line that carries `answer`, or `too_large` (the refusal of its request) when it does not
/// fit a frame.
fn answer_line(answer: RemoteActionMessage, too_large: Option<RemoteActionMessage>) -> String {
    match RemoteActionFrame::new(answer).encode() {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) => {
            let refused = too_large.map(crate::frame_line);
            refused.unwrap_or_else(|| crate::line_refusal("unavailable", &error.to_string()))
        }
    }
}

fn write_answer(outbound: &Arc<Outbound>, line: String) {
    let mut writer = Writer::new(Arc::clone(outbound));
    let mut line = line.into_bytes();
    line.push(b'\n');
    let _ = writer.write_all(&line).and_then(|()| writer.flush());
}

/// Write all of `bytes`, the first piece carrying `fds` (at most one batch of them).
fn send_all(socket: &UnixStream, bytes: &[u8], fds: &mut VecDeque<OwnedFd>) -> io::Result<()> {
    let mut rest = bytes;
    while !rest.is_empty() {
        let count = fds.len().min(BATCH);
        let sent = {
            let borrowed: Vec<BorrowedFd<'_>> =
                fds.iter().take(count).map(|fd| fd.as_fd()).collect();
            let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(BATCH))];
            let mut control = SendAncillaryBuffer::new(&mut space);
            if count > 0 && !control.push(SendAncillaryMessage::ScmRights(&borrowed)) {
                return Err(io::Error::other("a descriptor batch exceeds its buffer"));
            }
            #[cfg(any(target_os = "linux", target_os = "android"))]
            let flags = SendFlags::NOSIGNAL;
            #[cfg(not(any(target_os = "linux", target_os = "android")))]
            let flags = SendFlags::empty();
            match rustix::net::sendmsg(socket, &[IoSlice::new(rest)], &mut control, flags) {
                Ok(sent) => sent,
                Err(rustix::io::Errno::INTR) => continue,
                Err(error) => return Err(error.into()),
            }
        };
        // The kernel holds its own references to what it took.
        fds.drain(..count);
        rest = rest.get(sent..).unwrap_or_default();
    }
    Ok(())
}

/// The lines the router passes one side, read as a stream.
struct Lines {
    from: Receiver<Vec<u8>>,
    current: Vec<u8>,
    at: usize,
}

impl Lines {
    const fn new(from: Receiver<Vec<u8>>) -> Self {
        Self {
            from,
            current: Vec::new(),
            at: 0,
        }
    }
}

impl Read for Lines {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        while self.at >= self.current.len() {
            match self.from.recv() {
                Ok(next) => {
                    self.current = next;
                    self.at = 0;
                }
                Err(_) => return Ok(0),
            }
        }
        let left = self.current.get(self.at..).unwrap_or_default();
        let count = left.len().min(buffer.len());
        buffer
            .get_mut(..count)
            .unwrap_or_default()
            .copy_from_slice(left.get(..count).unwrap_or_default());
        self.at = self.at.saturating_add(count);
        Ok(count)
    }
}

/// Whether one end's link reaches the other end now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkStatus {
    /// The other end answers on the link.
    Linked,
    /// The link ended and is being made again: what a person is shown while what they see keeps
    /// what it last read.
    Reconnecting,
    /// The last try to link again failed, and another follows: why it failed.
    Unreachable { why: String },
}

/// Whether a call may be asked again on the next link when its link dropped before it was
/// answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Again {
    /// Never: the caller is told the link dropped, and decides itself.
    Never,
    /// Once: the call does the same however often it runs (a read, a look, a follow from a
    /// revision), so it is asked once more on the next link.
    Once,
}

/// How long a call that may be asked again waits for the next link before it is refused.
pub const RELINK_WAIT: Duration = Duration::from_secs(20);

/// Makes a new connection to the other end: the socket, or why there is none now.
pub type Dial = Box<dyn Fn() -> Result<UnixStream, String> + Send + Sync>;
/// Opens a connection the dial made as a link, with this end's providers serving it.
pub type Open = Box<dyn Fn(UnixStream) -> io::Result<Link> + Send + Sync>;
/// Told each new link before its callers are, to offer again what this end serves on it.
pub type Linked = Arc<dyn Fn(&Link) + Send + Sync>;
/// Told each time the status moved.
pub type Wake = Arc<dyn Fn(&LinkStatus) + Send + Sync>;

/// One end's link, kept standing across the other end's restarts ([`self`]). Cheap to clone.
#[derive(Clone)]
pub struct Relink(Arc<RelinkInner>);

struct RelinkInner {
    current: RwLock<Option<Link>>,
    generation: AtomicU64,
    status: Mutex<LinkStatus>,
    moved: Condvar,
    dial: Dial,
    open: Open,
    linked: Mutex<Vec<Linked>>,
    wakes: Mutex<Vec<Wake>>,
    stopped: AtomicBool,
    /// The calls that wait for the next link to be asked again on it.
    again: Mutex<Vec<Completer<Option<Link>>>>,
    /// Since when no link stands, while none does.
    down_since: Mutex<Option<tilo_clock::time::Instant>>,
}

/// How long the first try to link again waits after a failed one, and the longest it waits.
const DIAL_AGAIN: Duration = Duration::from_millis(100);
const DIAL_AGAIN_MOST: Duration = Duration::from_secs(2);

impl Relink {
    /// Keep `first` standing: when it ends, `dial` makes a new connection and `open` opens it,
    /// again and again until one stands or [`Self::stop`] is called.
    ///
    /// # Errors
    /// No thread could be started to keep the link.
    pub fn keep(first: Link, dial: Dial, open: Open) -> io::Result<Self> {
        let relink = Self(Arc::new(RelinkInner {
            current: RwLock::new(Some(first)),
            generation: AtomicU64::new(0),
            status: Mutex::new(LinkStatus::Linked),
            moved: Condvar::new(),
            dial,
            open,
            linked: Mutex::default(),
            wakes: Mutex::default(),
            stopped: AtomicBool::new(false),
            again: Mutex::default(),
            down_since: Mutex::default(),
        }));
        let kept = Arc::downgrade(&relink.0);
        std::thread::Builder::new()
            .name("tilo-relink".into())
            .spawn(move || keeping(&kept))?;
        Ok(relink)
    }

    /// The link that stands now, or what it waits for.
    ///
    /// # Errors
    /// No link stands: it is being made again.
    pub fn link(&self) -> Result<Link, LinkStatus> {
        let current = self.0.current.read_recover().clone();
        current
            .filter(|link| link.ended().is_none())
            .ok_or_else(|| {
                let status = self.0.status.lock_recover().clone();
                match status {
                    LinkStatus::Linked => LinkStatus::Reconnecting,
                    status => status,
                }
            })
    }

    /// Whether the link reaches the other end now.
    #[must_use]
    pub fn status(&self) -> LinkStatus {
        let status = self.0.status.lock_recover().clone();
        if status == LinkStatus::Linked {
            // The reader sees EOF before the keeper removes the old link.
            // Callers checking whether to start a write see the same answer
            // as a caller asking for the link itself.
            return self.link().err().unwrap_or(LinkStatus::Linked);
        }
        status
    }

    /// Which link stands: a new one counts one more.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.0.generation.load(Ordering::Acquire)
    }

    /// Tell `linked` of each new link before any caller asks on it, and once now of the link that
    /// stands, if one does.
    pub fn on_link(&self, linked: Linked) {
        if let Ok(link) = self.link() {
            linked(&link);
        }
        self.0.linked.lock_recover().push(linked);
    }

    /// Tell `wake` each time the status moves.
    pub fn on_status(&self, wake: Wake) {
        self.0.wakes.lock_recover().push(wake);
    }

    /// End the link for good: no new one is made.
    pub fn stop(&self) {
        self.0.stopped.store(true, Ordering::Release);
        if let Ok(link) = self.link() {
            link.end();
        }
        self.0.moved.notify_all();
        let waiting = std::mem::take(&mut *self.0.again.lock_recover());
        for waiting in waiting {
            waiting.complete(None);
        }
    }

    /// The link to ask a call that may run again on: the one that stands, else the next one, or
    /// `None` once none came within [`RELINK_WAIT`].
    fn next_link(&self, not: Option<&Link>) -> Pending<Option<Link>> {
        let (told, next) = pending();
        let mut again = self.0.again.lock_recover();
        match self.link() {
            Ok(link) if not.is_none_or(|not| !not.same(&link)) => {
                drop(again);
                told.complete(Some(link));
            }
            _ if self.0.stopped.load(Ordering::Acquire) => {
                drop(again);
                told.complete(None);
            }
            _ => again.push(told),
        }
        next
    }

    /// Invoke `request` on the other end, as [`Link::call`] does, on the link that stands: when
    /// that link drops before the answer comes, the caller is refused, or, with [`Again::Once`],
    /// the call is asked once more on the next link.
    pub fn call(
        &self,
        workspace: Option<String>,
        request: tilo_actions::remote::InvokeRequest,
        again: Again,
    ) -> impl Future<Output = Result<ActionOutput, ActionCallError>> + Send + 'static {
        let relink = self.clone();
        async move {
            let unlinked = |status: LinkStatus| ActionCallError::Unavailable {
                reason: match status {
                    LinkStatus::Unreachable { why } => why,
                    _ => "reconnecting to this device's daemon".to_owned(),
                },
            };
            let link = match relink.link() {
                Ok(link) => link,
                Err(status) if again == Again::Never => return Err(unlinked(status)),
                Err(status) => match relink.next_link(None).await.flatten() {
                    Some(link) => link,
                    None => return Err(unlinked(status)),
                },
            };
            let retried = request.clone();
            let answer = link.call(workspace.clone(), request).await;
            let dropped = link.ended().is_some();
            match answer {
                Err(ActionCallError::Unavailable { .. }) if dropped && again == Again::Once => {
                    let Some(next) = relink.next_link(Some(&link)).await.flatten() else {
                        return Err(unlinked(relink.status()));
                    };
                    // The same call by the same id: an end that saw it answers it as it did.
                    next.call(workspace, retried).await
                }
                answer => answer,
            }
        }
    }
}

impl RelinkInner {
    fn set(&self, status: &LinkStatus) {
        let moved = {
            let mut held = self.status.lock_recover();
            let moved = *held != *status;
            held.clone_from(status);
            moved
        };
        if moved {
            let wakes = self.wakes.lock_recover().clone();
            for wake in wakes {
                wake(status);
            }
        }
    }
}

/// Keep the link standing until it is stopped or nobody holds it.
fn keeping(kept: &std::sync::Weak<RelinkInner>) {
    loop {
        let closed = {
            let Some(inner) = kept.upgrade() else { return };
            let current = inner.current.read_recover().clone();
            match current {
                Some(link) => link.closed(),
                None => Pending::ready(String::new()),
            }
        };
        let why = closed.wait().unwrap_or_default();
        let Some(inner) = kept.upgrade() else { return };
        if inner.stopped.load(Ordering::Acquire) {
            return;
        }
        tracing::info!(%why, "the link ended; linking again");
        *inner.current.write_recover() = None;
        *inner.down_since.lock_recover() = Some(tilo_clock::now());
        inner.set(&LinkStatus::Reconnecting);
        let mut wait = DIAL_AGAIN;
        let link = loop {
            refuse_waiting_after(&inner);
            if inner.stopped.load(Ordering::Acquire) {
                return;
            }
            match (inner.dial)().and_then(|stream| {
                (inner.open)(stream).map_err(|error| format!("the new link does not open: {error}"))
            }) {
                Ok(link) => break link,
                Err(why) => {
                    tracing::warn!(%why, "the other end of the link did not answer");
                    inner.set(&LinkStatus::Unreachable { why });
                    drop(inner.moved.wait_timeout(inner.status.lock_recover(), wait));
                    wait = wait.saturating_mul(2).min(DIAL_AGAIN_MOST);
                    // A call waiting for a link that does not come is refused, never parked.
                    refuse_waiting_after(&inner);
                }
            }
        };
        let linked = inner.linked.lock_recover().clone();
        for told in &linked {
            told(&link);
        }
        *inner.current.write_recover() = Some(link.clone());
        *inner.down_since.lock_recover() = None;
        inner.generation.fetch_add(1, Ordering::AcqRel);
        inner.set(&LinkStatus::Linked);
        let waiting = std::mem::take(&mut *inner.again.lock_recover());
        for waiting in waiting {
            waiting.complete(Some(link.clone()));
        }
        drop(inner);
    }
}

/// Refuse the calls that wait for a link once none stood for [`RELINK_WAIT`]: they are told the
/// link is still down.
fn refuse_waiting_after(inner: &RelinkInner) {
    let since = *inner
        .down_since
        .lock_recover()
        .get_or_insert_with(tilo_clock::now);
    if tilo_clock::now().saturating_duration_since(since) >= RELINK_WAIT {
        let waiting = std::mem::take(&mut *inner.again.lock_recover());
        for waiting in waiting {
            waiting.complete(None);
        }
    }
}

#[cfg(test)]
#[path = "link_tests.rs"]
mod tests;
