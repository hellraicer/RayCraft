//! The plugin's side of a job: [`HostLink`] asks the host for the scene and
//! meshes, reports progress and notices a cancel.
//!
//! Requests are synchronous on purpose: one call, one answer, so a plugin can
//! never have two requests open (contract rule). Reading only exists inside
//! `PluginCapabilities::job`, so it cannot happen outside a job either.

use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

use crate::frame::{read_frame, write_json, Frame, FrameError, FrameKind};
use crate::protocol::{HostMessage, PluginMessage};
use crate::read::{
    check_mesh_header, limits, MeshData, MeshReadRequest, ReadError, SceneReadRequest,
    SceneReadResult, FEATURE_MESH_READ, FEATURE_SCENE_READ,
};

/// What came off the control channel.
pub(crate) enum Incoming {
    Frame(Frame),
    Closed,
    Failed(String),
    TimedOut,
}

/// Where frames come from. A blocking reader cannot be polled, so with
/// [`crate::serve`] a cancel is only seen while the plugin waits for an answer;
/// [`crate::serve_stdio`] reads on a thread and sees it at any time.
pub(crate) trait FrameSource {
    fn next(&mut self, timeout: Option<Duration>) -> Incoming;
    /// Non-blocking; `None` when nothing is there (or the source cannot tell).
    fn poll(&mut self) -> Option<Incoming>;
}

fn from_read<R: Read>(reader: &mut R) -> Incoming {
    match read_frame(reader) {
        Ok(Some(frame)) => Incoming::Frame(frame),
        Ok(None) | Err(FrameError::Closed) => Incoming::Closed,
        Err(error) => Incoming::Failed(error.to_string()),
    }
}

pub(crate) struct BlockingSource<R> {
    reader: R,
}

impl<R: Read> BlockingSource<R> {
    pub(crate) fn new(reader: R) -> Self {
        Self { reader }
    }
}

impl<R: Read> FrameSource for BlockingSource<R> {
    fn next(&mut self, _timeout: Option<Duration>) -> Incoming {
        from_read(&mut self.reader)
    }
    fn poll(&mut self) -> Option<Incoming> {
        None
    }
}

pub(crate) struct ThreadedSource {
    receiver: Receiver<Incoming>,
}

impl ThreadedSource {
    pub(crate) fn spawn<R: Read + Send + 'static>(mut reader: R) -> Self {
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || loop {
            let item = from_read(&mut reader);
            let last = !matches!(item, Incoming::Frame(_));
            if sender.send(item).is_err() || last {
                break;
            }
        });
        Self { receiver }
    }
}

impl FrameSource for ThreadedSource {
    fn next(&mut self, timeout: Option<Duration>) -> Incoming {
        match timeout {
            Some(timeout) => match self.receiver.recv_timeout(timeout) {
                Ok(item) => item,
                Err(RecvTimeoutError::Timeout) => Incoming::TimedOut,
                Err(RecvTimeoutError::Disconnected) => Incoming::Closed,
            },
            None => self.receiver.recv().unwrap_or(Incoming::Closed),
        }
    }
    fn poll(&mut self) -> Option<Incoming> {
        match self.receiver.try_recv() {
            Ok(item) => Some(item),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Incoming::Closed),
        }
    }
}

/// Answers the plugin gave up on (cancel or timeout). Their late frames are
/// dropped instead of breaking the session. Lives across jobs.
#[derive(Default)]
pub(crate) struct Leftovers {
    stray: Vec<u64>,
    skip_bulk: u64,
}

impl Leftovers {
    /// `true` when `frame` was a late answer (or one of its chunks) and is gone.
    pub(crate) fn absorb(&mut self, frame: &Frame) -> bool {
        if frame.kind == FrameKind::Bulk {
            if self.skip_bulk > 0 {
                self.skip_bulk -= 1;
                return true;
            }
            return false;
        }
        let Ok(message) = serde_json::from_slice::<HostMessage>(&frame.payload) else {
            return false;
        };
        let (id, chunks) = match &message {
            HostMessage::SceneReadResult(result) => (result.id, 0),
            HostMessage::MeshReadResult(result) => (result.id, result.chunk_count),
            HostMessage::ReadError(error) => (error.id, 0),
            _ => return false,
        };
        if let Some(position) = self.stray.iter().position(|stray| *stray == id) {
            self.stray.remove(position);
            self.skip_bulk += chunks;
            return true;
        }
        false
    }
}

/// Why a read did not return data.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ReadFailure {
    /// The host answered `readError`. Its `code` goes into `jobDone` unchanged.
    Host(ReadError),
    /// The host's `hello.features` did not offer this read; nothing was sent.
    NotOffered(&'static str),
    /// The host cancelled the job. Return [`crate::JobOutcome::Cancelled`].
    Cancelled,
    /// The host closed the channel or said `shutdown`.
    Closed,
    /// No answer within the contract's deadline (only with `serve_stdio`).
    Timeout,
    /// The answer arrived but did not check out (hash, layout, index range).
    Invalid(String),
    /// The exchange is out of step; the SDK ends the session with `error`.
    Protocol(String),
}

impl ReadFailure {
    /// The `jobDone` code for a job that fails on this read.
    pub fn code(&self) -> &str {
        match self {
            Self::Host(error) => &error.code,
            Self::NotOffered(_) => crate::read::codes::NOT_PERMITTED,
            _ => crate::read::codes::INTERNAL,
        }
    }
}

impl std::fmt::Display for ReadFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Host(error) => write!(f, "host answered {}: {}", error.code, error.message),
            Self::NotOffered(feature) => write!(f, "the host does not offer {feature}"),
            Self::Cancelled => write!(f, "the job was cancelled"),
            Self::Closed => write!(f, "the host closed the channel"),
            Self::Timeout => write!(f, "the host did not answer in time"),
            Self::Invalid(detail) => write!(f, "invalid answer: {detail}"),
            Self::Protocol(detail) => write!(f, "protocol error: {detail}"),
        }
    }
}

impl std::error::Error for ReadFailure {}

/// Why [`HostLink::send_block`] did not send.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum BlockFailure {
    /// The host did not offer `actions2`: answer like a v1 job.
    NotOffered,
    /// The block breaks the contract; nothing was sent.
    Invalid(Vec<String>),
    /// A job limit (`result-too-large`, `too-many-blocks`); nothing was sent.
    Limit(&'static str),
    /// The host closed the channel.
    Closed,
}

impl std::fmt::Display for BlockFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotOffered => write!(f, "the host does not offer actions2"),
            Self::Invalid(problems) => write!(f, "invalid block: {}", problems.join("; ")),
            Self::Limit(code) => write!(f, "block limit: {code}"),
            Self::Closed => write!(f, "the host closed the channel"),
        }
    }
}

impl std::error::Error for BlockFailure {}

/// The job's connection to the host. Only exists inside a job.
pub struct HostLink<'a> {
    source: &'a mut dyn FrameSource,
    output: &'a mut dyn Write,
    leftovers: &'a mut Leftovers,
    job_message_id: u64,
    features: &'a [String],
    threaded: bool,
    next_request: u64,
    blocks: crate::actions::BlockBudget,
    pub(crate) cancelled: bool,
    pub(crate) closed: bool,
    pub(crate) broken: Option<(String, String)>,
}

impl<'a> HostLink<'a> {
    pub(crate) fn new(
        source: &'a mut dyn FrameSource,
        output: &'a mut dyn Write,
        leftovers: &'a mut Leftovers,
        job_message_id: u64,
        features: &'a [String],
        threaded: bool,
        first_request: u64,
    ) -> Self {
        Self {
            source,
            output,
            leftovers,
            job_message_id,
            features,
            threaded,
            next_request: first_request,
            blocks: crate::actions::BlockBudget::default(),
            cancelled: false,
            closed: false,
            broken: None,
        }
    }

    pub(crate) fn next_request_id(&self) -> u64 {
        self.next_request
    }

    /// Whether the host's `hello.features` names `feature` (`sceneRead`, `meshRead`).
    pub fn host_offers(&self, feature: &str) -> bool {
        self.features.iter().any(|item| item == feature)
    }

    /// `true` once the host cancelled, closed the channel or broke the protocol.
    /// Check it between steps: the host waits 2 s for `jobCancelled`, then ends
    /// the process. Seen at any time with `serve_stdio`; with `serve` only while
    /// waiting for an answer.
    pub fn is_cancelled(&mut self) -> bool {
        while !self.stopped() {
            let Some(item) = self.source.poll() else {
                break;
            };
            self.idle_frame(item);
        }
        self.stopped()
    }

    fn stopped(&self) -> bool {
        self.cancelled || self.closed || self.broken.is_some()
    }

    fn break_with(&mut self, code: &str, message: String) -> ReadFailure {
        if self.broken.is_none() {
            self.broken = Some((code.to_string(), message.clone()));
        }
        ReadFailure::Protocol(message)
    }

    /// A frame that arrived while no request was open.
    fn idle_frame(&mut self, item: Incoming) {
        match item {
            Incoming::Frame(frame) => {
                if self.leftovers.absorb(&frame) {
                    return;
                }
                if frame.kind == FrameKind::Bulk {
                    self.break_with("unexpected-frame", "a bulk frame arrived with no mesh answer open".into());
                    return;
                }
                match serde_json::from_slice::<HostMessage>(&frame.payload) {
                    Ok(HostMessage::JobCancel { id }) if id == self.job_message_id => self.cancelled = true,
                    Ok(HostMessage::JobCancel { .. }) => {}
                    Ok(HostMessage::Shutdown) => self.closed = true,
                    Ok(_) => {
                        self.break_with("unexpected-frame", "the host sent a request during a job".into());
                    }
                    Err(error) => {
                        self.break_with("malformed-message", format!("not a control message: {error}"));
                    }
                }
            }
            Incoming::Closed => self.closed = true,
            Incoming::Failed(error) => {
                self.break_with("malformed-message", error);
            }
            Incoming::TimedOut => {}
        }
    }

    fn stop_reason(&self) -> ReadFailure {
        if let Some((_, message)) = &self.broken {
            ReadFailure::Protocol(message.clone())
        } else if self.closed {
            ReadFailure::Closed
        } else {
            ReadFailure::Cancelled
        }
    }

    fn send(&mut self, message: &PluginMessage) -> Result<(), ReadFailure> {
        write_json(&mut self.output, message).map_err(|_| {
            self.closed = true;
            ReadFailure::Closed
        })
    }

    /// Reports progress (`progress{id, done, total}` with the job's id).
    pub fn progress(&mut self, done: u32, total: u32) -> Result<(), ReadFailure> {
        self.send(&PluginMessage::Progress {
            id: self.job_message_id,
            done,
            total,
        })
    }

    /// Sends one result block (actions contract v2) before `jobDone`. Checked
    /// first with [`crate::actions::check_block`] and the job's budget; a
    /// block that would break the contract is not sent.
    pub fn send_block(&mut self, block: serde_json::Value) -> Result<(), BlockFailure> {
        use crate::actions::{check_block, BlockContext, BlockVerdict, FEATURE_ACTIONS};
        if !self.host_offers(FEATURE_ACTIONS) {
            return Err(BlockFailure::NotOffered);
        }
        let ctx = BlockContext { model_ids: None, choices_job: true };
        if let BlockVerdict::Invalid(problems) = check_block(&block, &ctx) {
            return Err(BlockFailure::Invalid(problems));
        }
        let id = block.get("id").and_then(serde_json::Value::as_str).unwrap_or("").to_string();
        let message = PluginMessage::ResultBlock { id: self.job_message_id, block };
        let bytes = serde_json::to_vec(&message).map_err(|e| BlockFailure::Invalid(vec![e.to_string()]))?;
        // Frame length = payload + kind byte; the host counts the payload.
        self.blocks.admit(bytes.len()).map_err(BlockFailure::Limit)?;
        if !self.blocks.claim_id(&id) {
            return Err(BlockFailure::Invalid(vec![format!("block id '{id}' used twice")]));
        }
        crate::frame::write_frame(&mut self.output, FrameKind::Json, &bytes).map_err(|_| {
            self.closed = true;
            BlockFailure::Closed
        })
    }

    fn take_request_id(&mut self) -> u64 {
        let id = self.next_request;
        self.next_request += 1;
        id
    }

    /// Waits for the answer to `request`. A cancel ends the wait at once; the
    /// late answer is dropped when it comes.
    fn await_answer(&mut self, request: u64, timeout: Duration) -> Result<HostMessage, ReadFailure> {
        let deadline = Instant::now() + timeout;
        loop {
            let wait = self
                .threaded
                .then(|| deadline.saturating_duration_since(Instant::now()));
            let frame = match self.source.next(wait) {
                Incoming::Frame(frame) => frame,
                Incoming::Closed => {
                    self.closed = true;
                    return Err(ReadFailure::Closed);
                }
                Incoming::Failed(error) => return Err(self.break_with("malformed-message", error)),
                Incoming::TimedOut => {
                    self.leftovers.stray.push(request);
                    return Err(ReadFailure::Timeout);
                }
            };
            if self.leftovers.absorb(&frame) {
                continue;
            }
            if frame.kind == FrameKind::Bulk {
                return Err(self.break_with("unexpected-frame", "a bulk frame arrived before its header".into()));
            }
            if frame.payload.len() > limits::MAX_RESULT_HEADER_BYTES {
                return Err(self.break_with("message-too-large", "an answer header is above 1 MiB".into()));
            }
            let message = match serde_json::from_slice::<HostMessage>(&frame.payload) {
                Ok(message) => message,
                Err(error) => {
                    return Err(self.break_with("malformed-message", format!("not a control message: {error}")))
                }
            };
            let is_answer = match &message {
                HostMessage::SceneReadResult(result) => result.id == request,
                HostMessage::MeshReadResult(result) => result.id == request,
                _ => false,
            };
            if is_answer {
                return Ok(message);
            }
            match message {
                HostMessage::JobCancel { id } if id == self.job_message_id => {
                    self.cancelled = true;
                    self.leftovers.stray.push(request);
                    return Err(ReadFailure::Cancelled);
                }
                HostMessage::JobCancel { .. } => {}
                HostMessage::Shutdown => {
                    self.closed = true;
                    return Err(ReadFailure::Closed);
                }
                HostMessage::ReadError(error) if error.id == request => {
                    return Err(ReadFailure::Host(error))
                }
                _ => {
                    return Err(self.break_with(
                        "unexpected-frame",
                        format!("answer for another request or a request during a job (waiting for {request})"),
                    ))
                }
            }
        }
    }

    /// Reads the scene: plates, printer, resin and every model (hidden ones
    /// with `visible: false`). No geometry.
    pub fn scene_read(&mut self) -> Result<SceneReadResult, ReadFailure> {
        if self.is_cancelled() {
            return Err(self.stop_reason());
        }
        if !self.host_offers(FEATURE_SCENE_READ) {
            return Err(ReadFailure::NotOffered(FEATURE_SCENE_READ));
        }
        let id = self.take_request_id();
        self.send(&PluginMessage::SceneRead(SceneReadRequest::new(id)))?;
        match self.await_answer(id, limits::SCENE_READ_TIMEOUT + Duration::from_secs(5))? {
            HostMessage::SceneReadResult(result) => {
                if result.contract != crate::read::SCENE_READ_CONTRACT
                    || result.contract_version != crate::read::READ_CONTRACT_VERSION
                {
                    return Err(ReadFailure::Invalid(format!(
                        "scene answer names {} v{}",
                        result.contract, result.contract_version
                    )));
                }
                Ok(*result)
            }
            _ => unreachable!("await_answer returns only answers"),
        }
    }

    /// Reads one model's welded mesh in model (file) space, checked chunk by
    /// chunk. `scene_revision` is the revision from `scene_read`; on
    /// `stale-revision` read the scene again (meshes with the same
    /// `geometryRevision` may be kept).
    pub fn mesh_read(
        &mut self,
        model_id: &str,
        scene_revision: u64,
        max_chunk_bytes: Option<u64>,
    ) -> Result<MeshData, ReadFailure> {
        if self.is_cancelled() {
            return Err(self.stop_reason());
        }
        if !self.host_offers(FEATURE_MESH_READ) {
            return Err(ReadFailure::NotOffered(FEATURE_MESH_READ));
        }
        let id = self.take_request_id();
        self.send(&PluginMessage::MeshRead(MeshReadRequest::new(
            id,
            model_id,
            scene_revision,
            max_chunk_bytes,
        )))?;
        let deadline = Instant::now() + limits::MESH_READ_TIMEOUT + Duration::from_secs(5);
        let header = match self.await_answer(id, limits::MESH_READ_TIMEOUT + Duration::from_secs(5))? {
            HostMessage::MeshReadResult(result) => *result,
            _ => unreachable!("await_answer returns only answers"),
        };
        if let Err(detail) = check_mesh_header(&header) {
            // The chunk count cannot be trusted, so the stream is out of step.
            return Err(self.break_with("invalid-mesh-header", detail));
        }
        let mut bulk = Vec::with_capacity(header.bulk_bytes as usize);
        let mut problem = None;
        for chunk in &header.chunks {
            let frame = loop {
                let wait = self
                    .threaded
                    .then(|| deadline.saturating_duration_since(Instant::now()));
                match self.source.next(wait) {
                    Incoming::Frame(frame) if frame.kind == FrameKind::Bulk => break frame,
                    Incoming::Frame(frame) => {
                        // Only a cancel may cross the chunks; it is honoured after them.
                        match serde_json::from_slice::<HostMessage>(&frame.payload) {
                            Ok(HostMessage::JobCancel { id }) if id == self.job_message_id => {
                                self.cancelled = true
                            }
                            _ => {
                                return Err(self.break_with(
                                    "unexpected-frame",
                                    "a JSON frame arrived between mesh chunks".into(),
                                ))
                            }
                        }
                    }
                    Incoming::Closed => {
                        self.closed = true;
                        return Err(ReadFailure::Closed);
                    }
                    Incoming::Failed(error) => return Err(self.break_with("malformed-message", error)),
                    Incoming::TimedOut => {
                        return Err(self.break_with("timeout", "mesh chunks stopped arriving".into()))
                    }
                }
            };
            if frame.payload.len() as u64 != chunk.byte_length {
                problem.get_or_insert(format!(
                    "chunk {} has {} bytes, announced {}",
                    chunk.chunk_index,
                    frame.payload.len(),
                    chunk.byte_length
                ));
            }
            bulk.extend_from_slice(&frame.payload);
        }
        if self.cancelled {
            return Err(ReadFailure::Cancelled);
        }
        if let Some(problem) = problem {
            return Err(ReadFailure::Invalid(problem));
        }
        if header.model_id != model_id {
            return Err(ReadFailure::Invalid(format!(
                "asked for {model_id}, got {}",
                header.model_id
            )));
        }
        MeshData::new(header, bulk).map_err(ReadFailure::Invalid)
    }
}
