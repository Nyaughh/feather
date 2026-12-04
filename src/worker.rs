//! Background work. Nothing that touches the disk for longer than a single
//! directory listing, and nothing that runs `git`, happens on the UI thread.
//!
//! Each repository in the open folder gets a worker of its own: its local git
//! commands run one at a time on a dedicated thread (they share the index
//! lock), and that thread polls for outside changes - a new status, a
//! different diff - and only wakes the UI when something actually changed, so
//! an idle window does no drawing at all. The folder itself has one more
//! worker, for files: it loads and watches them, searches, and looks for
//! repositories appearing or going away.
//!
//! Network commands and file loads get their own short-lived threads so a slow
//! push or a huge file never delays a status refresh.

use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::diff::{self, Diff};
use crate::document::{self, Body, FileStamp, Highlights, LoadedFile};
use crate::git::{
    self, BlameLine, Branch, Change, Commit, CommitInfo, SearchOptions, SearchResults, Stash,
    Status, Worktree,
};
use crate::repos::{self, Found, Scan};

/// How often to look for outside changes while the window has focus.
const POLL_INTERVAL: Duration = Duration::from_secs(2);
/// Branches and worktrees change less often than files; check every few polls.
const REFS_EVERY: u32 = 5;
/// How often to fetch from the remote when that is turned on.
const FETCH_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// A repository other than the one the Git tab shows reads its status only
/// every few polls, so many repositories cost little more than one.
const BACKGROUND_EVERY: u32 = 3;
/// Look for repositories added to or removed from the folder every few polls.
const SCAN_EVERY: u32 = 5;
/// At most this many automatic fetches at once, however many repositories.
const MAX_FETCHES: usize = 2;
/// Automatic fetches running right now, across every repository.
static FETCHES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Tokens are unique across every worker, so a late reply from one
/// repository can never be taken for another's.
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub enum Action {
    Stage(Vec<String>),
    Unstage(Vec<String>),
    StageAll,
    UnstageAll,
    Discard(Change),
    /// Throw away every unstaged change.
    DiscardAll,
    Commit(String),
    /// Stage everything, then commit it.
    CommitAll(String),
    /// Fold what is staged into the last commit; an empty message keeps its own.
    Amend(String),
    /// Stage everything, then fold it into the last commit.
    AmendAll(String),
    /// Take back the last commit, leaving its changes staged.
    UndoCommit,
    /// Set every change aside.
    Stash,
    StashApply(usize),
    StashPop(usize),
    StashDrop(usize),
    Switch(String),
    /// Check out a branch that only exists on a remote (`origin/name`).
    Track(String),
    CreateBranch(String),
    Fetch,
    Pull,
    Push {
        has_upstream: bool,
    },
}

impl Action {
    fn is_network(&self) -> bool {
        matches!(self, Self::Fetch | Self::Pull | Self::Push { .. })
    }

    /// Present-tense label shown while the action runs.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Stage(_) | Self::StageAll => "Staging…",
            Self::Unstage(_) | Self::UnstageAll => "Unstaging…",
            Self::Discard(_) | Self::DiscardAll => "Discarding…",
            Self::Commit(_) | Self::CommitAll(_) | Self::Amend(_) | Self::AmendAll(_) => {
                "Committing…"
            }
            Self::UndoCommit => "Undoing…",
            Self::Stash => "Stashing…",
            Self::StashApply(_) | Self::StashPop(_) => "Applying…",
            Self::StashDrop(_) => "Deleting…",
            Self::Switch(_) | Self::Track(_) | Self::CreateBranch(_) => "Switching…",
            Self::Fetch => "Fetching…",
            Self::Pull => "Pulling…",
            Self::Push { .. } => "Pushing…",
        }
    }
}

/// What the content area is showing, so the poller knows what to keep fresh.
#[derive(Clone, Debug, Default)]
pub enum Watch {
    #[default]
    Nothing,
    File {
        rel: String,
        stamp: FileStamp,
    },
    Diff {
        change: Change,
        staged: bool,
        token: u64,
    },
}

enum Job {
    Refresh,
    /// Look for repositories in the folder now.
    Scan,
    Diff {
        change: Change,
        staged: bool,
        token: u64,
    },
    Act(Action),
    Commit {
        hash: String,
        token: u64,
    },
    CommitInfo(String),
}

pub enum Event {
    Status(Result<Status, String>),
    /// The repository's `owner/name` on GitHub, if it is there.
    GitHub(Option<String>),
    /// The repositories in the folder, when they change.
    Repos(Found),
    Refs(Refs),
    Diff {
        token: u64,
        result: Result<Diff, String>,
    },
    ActionDone {
        action: Action,
        result: Result<(), String>,
    },
    File {
        token: u64,
        file: LoadedFile,
    },
    Highlights {
        token: u64,
        highlights: Highlights,
    },
    /// The watched file changed on disk.
    FileChanged {
        rel: String,
    },
    /// Results of a search across the repository.
    Search {
        token: u64,
        result: Result<SearchResults, String>,
    },
    /// Every file that quick open can offer.
    Files(Vec<String>),
    /// What a commit changed.
    Commit {
        token: u64,
        result: Result<CommitDetail, String>,
    },
    /// The details for a commit's hover card.
    CommitInfo {
        hash: String,
        result: Result<CommitInfo, String>,
    },
    /// Who last changed each line of a file.
    Blame {
        rel: String,
        lines: Vec<BlameLine>,
    },
    /// Syntax colors for text being edited, as it stood at `version`.
    EditHighlights {
        rel: String,
        version: u64,
        highlights: Highlights,
    },
}

/// State shared between the UI and the git thread.
#[derive(Default)]
struct Shared {
    /// Poll only while the window is focused.
    active: AtomicBool,
    /// This is the repository the Git tab shows, so it is kept fresh first.
    selected: AtomicBool,
    /// How to look for repositories; `None` for a repository's own worker.
    scan: Mutex<Option<Scan>>,
    /// Fetch from the remote every so often.
    auto_fetch: AtomicBool,
    blame: AtomicBool,
    /// A background fetch is running / has just finished.
    fetching: AtomicBool,
    fetched: AtomicBool,
    watch: Mutex<Watch>,
}

/// Sends events to the UI and wakes it.
#[derive(Clone)]
struct Outbox {
    tx: Sender<Event>,
    ctx: egui::Context,
}

impl Outbox {
    fn send(&self, event: Event) {
        if self.tx.send(event).is_ok() {
            self.ctx.request_repaint();
        }
    }
}

/// The parts of a repository that change less often than its files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Refs {
    pub branches: Vec<Branch>,
    pub worktrees: Vec<Worktree>,
    pub stashes: Vec<Stash>,
    pub commits: Vec<Commit>,
}

/// What a commit changed, for the commit view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDetail {
    pub message: String,
    pub files: Vec<diff::FileDiff>,
}

/// The history as last read, and what it was read at. Walking history can
/// take a while in a big repository, so it is read again only when HEAD, the
/// upstream or a branch has moved.
#[derive(Default)]
struct LogCache {
    key: Option<String>,
    commits: Vec<Commit>,
}

fn read_refs(root: &Path, cache: &mut LogCache) -> Refs {
    let branches = git::branches(root).unwrap_or_default();
    let key = git::history_key(root);
    if key.is_none() || key != cache.key {
        cache.commits = git::log(root).unwrap_or_default();
        cache.key = key;
    }
    Refs {
        branches,
        worktrees: git::worktrees(root).unwrap_or_default(),
        stashes: git::stashes(root).unwrap_or_default(),
        commits: cache.commits.clone(),
    }
}

pub struct Worker {
    root: PathBuf,
    jobs: Sender<Job>,
    outbox: Outbox,
    events: Receiver<Event>,
    shared: Arc<Shared>,
    /// Token of the most recent file request; older loads abandon their work.
    file_generation: Arc<AtomicU64>,
    /// Likewise for re-highlighting text as it is edited.
    edit_generation: Arc<AtomicU64>,
    /// And for searches: typing more cancels the search for what came before.
    search_generation: Arc<AtomicU64>,
}

/// Where a search or a file listing looks: a repository, or the whole
/// folder when it is not one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    /// Where it is in the folder; empty for the folder itself.
    pub prefix: String,
    pub root: PathBuf,
    pub is_git: bool,
}

impl Worker {
    /// The worker for the open folder's files. It watches the open file and
    /// looks for repositories as `scan` says.
    pub fn folder(root: &Path, scan: Scan, ctx: &egui::Context) -> Self {
        let worker = Self::new(root, false, false, true, ctx);
        if let Ok(mut current) = worker.shared.scan.lock() {
            *current = Some(scan);
        }
        let _ = worker.jobs.send(Job::Scan);
        worker
    }

    /// The worker for one repository's git state. `github` is whether to
    /// find out if it is on GitHub, when that is not known already;
    /// `selected` whether it starts as the repository the Git tab shows.
    pub fn repository(root: &Path, github: bool, selected: bool, ctx: &egui::Context) -> Self {
        Self::new(root, true, github, selected, ctx)
    }

    fn new(root: &Path, is_git: bool, github: bool, selected: bool, ctx: &egui::Context) -> Self {
        let (jobs, job_rx) = mpsc::channel::<Job>();
        let (tx, events) = mpsc::channel::<Event>();
        let outbox = Outbox {
            tx,
            ctx: ctx.clone(),
        };
        let shared = Arc::new(Shared::default());
        shared.active.store(true, Ordering::Relaxed);
        shared.selected.store(selected, Ordering::Relaxed);
        let git_thread = GitThread {
            root: root.to_owned(),
            is_git,
            github,
            last_scan: None,
            outbox: outbox.clone(),
            shared: shared.clone(),
            last_status: None,
            last_diff: None,
            last_refs: None,
            log_cache: LogCache::default(),
            polls: 0,
            last_fetch: None,
        };
        thread::Builder::new()
            .name("feather-git".into())
            .spawn(move || git_thread.run(&job_rx))
            .expect("spawn git thread");
        Self {
            root: root.to_owned(),
            jobs,
            outbox,
            events,
            shared,
            file_generation: Arc::new(AtomicU64::new(0)),
            edit_generation: Arc::new(AtomicU64::new(0)),
            search_generation: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn poll(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    pub fn token(&mut self) -> u64 {
        NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
    }

    /// Whether this is the repository the Git tab shows. One that is not
    /// reads its status less often and leaves its branches and history be.
    /// Becoming it reads everything at once.
    pub fn set_selected(&self, selected: bool) {
        if self.shared.selected.swap(selected, Ordering::Relaxed) != selected && selected {
            self.refresh();
        }
    }

    /// Changes how to look for repositories, looking again if it changed.
    pub fn set_scan(&self, scan: Scan) {
        let changed = match self.shared.scan.lock() {
            Ok(mut current) if *current != Some(scan) && current.is_some() => {
                *current = Some(scan);
                true
            }
            _ => false,
        };
        if changed {
            self.rescan();
        }
    }

    /// Looks for repositories in the folder now.
    pub fn rescan(&self) {
        let _ = self.jobs.send(Job::Scan);
    }

    /// Turns background polling on or off (it is pointless while unfocused).
    pub fn set_active(&self, active: bool) {
        self.shared.active.store(active, Ordering::Relaxed);
    }

    /// Whether to fetch from the remote every few minutes.
    /// Turns blame lookups on or off. Returns whether that changed anything.
    pub fn set_blame(&self, on: bool) -> bool {
        self.shared.blame.swap(on, Ordering::Relaxed) != on
    }

    pub fn set_auto_fetch(&self, on: bool) {
        self.shared.auto_fetch.store(on, Ordering::Relaxed);
    }

    /// Tells the poller what is on screen.
    pub fn watch(&self, watch: Watch) {
        if let Ok(mut current) = self.shared.watch.lock() {
            *current = watch;
        }
    }

    /// Asks for a fresh status now; the result is always reported.
    pub fn refresh(&self) {
        let _ = self.jobs.send(Job::Refresh);
    }

    /// Requests a diff and keeps watching it for changes.
    pub fn diff(&mut self, change: Change, staged: bool) -> u64 {
        let token = self.token();
        self.watch(Watch::Diff {
            change: change.clone(),
            staged,
            token,
        });
        let _ = self.jobs.send(Job::Diff {
            change,
            staged,
            token,
        });
        token
    }

    /// Loads what a commit changed.
    pub fn commit(&mut self, hash: String) -> u64 {
        let token = self.token();
        let _ = self.jobs.send(Job::Commit { hash, token });
        token
    }

    /// Loads the details shown when hovering a commit.
    pub fn commit_info(&self, hash: String) {
        let _ = self.jobs.send(Job::CommitInfo(hash));
    }

    pub fn act(&self, action: Action) {
        if action.is_network() {
            let (root, outbox) = (self.root.clone(), self.outbox.clone());
            let jobs = self.jobs.clone();
            thread::spawn(move || {
                let result = run_action(&root, &action);
                outbox.send(Event::ActionDone { action, result });
                // Status and refs are always read on the git thread, so each
                // has one source.
                let _ = jobs.send(Job::Refresh);
            });
        } else {
            let _ = self.jobs.send(Job::Act(action));
        }
    }

    /// Searches file contents in each of `scopes`, in order. A newer search
    /// cancels this one.
    pub fn search(&mut self, query: String, options: SearchOptions, scopes: Vec<Scope>) -> u64 {
        let token = self.token();
        self.search_generation.store(token, Ordering::Relaxed);
        let generation = self.search_generation.clone();
        let outbox = self.outbox.clone();
        thread::spawn(move || {
            let cancelled = || generation.load(Ordering::Relaxed) != token;
            let result = search_scopes(&scopes, &query, options, &cancelled);
            if !cancelled() {
                outbox.send(Event::Search { token, result });
            }
        });
        token
    }

    /// Lists the files in `scopes` for quick open.
    pub fn list_files(&self, scopes: Vec<Scope>) {
        let outbox = self.outbox.clone();
        thread::spawn(move || {
            let mut all = Vec::new();
            let mut any = false;
            for scope in &scopes {
                let Ok(files) = git::list_files(&scope.root) else {
                    continue;
                };
                any = true;
                // A repository inside another is listed by it as one folder.
                all.extend(
                    files
                        .iter()
                        .filter(|f| !f.ends_with('/'))
                        .map(|f| repos::join(&scope.prefix, f)),
                );
            }
            if any {
                all.sort_unstable();
                all.dedup();
                outbox.send(Event::Files(all));
            }
        });
    }

    /// Looks up who last changed each line of a file: `rel` from the
    /// folder, which is `path` in the repository at `repo`.
    pub fn blame(&self, repo: &Path, path: &str, rel: &str) {
        if !self.shared.blame.load(Ordering::Relaxed) {
            return;
        }
        let (root, outbox) = (repo.to_owned(), self.outbox.clone());
        let (path, rel) = (path.to_owned(), rel.to_owned());
        thread::spawn(move || {
            // Untracked and brand-new files simply have no blame.
            if let Ok(lines) = git::blame(&root, &path) {
                outbox.send(Event::Blame { rel, lines });
            }
        });
    }

    /// Re-highlights text that is being edited. A newer request cancels this one.
    pub fn highlight_edit(&mut self, rel: &str, text: String, version: u64) {
        let token = self.token();
        self.edit_generation.store(token, Ordering::Relaxed);
        let generation = self.edit_generation.clone();
        let (outbox, rel) = (self.outbox.clone(), rel.to_owned());
        thread::spawn(move || {
            if let Some(highlights) = document::highlight_text(&text, &rel, &generation, token) {
                outbox.send(Event::EditHighlights {
                    rel,
                    version,
                    highlights,
                });
            }
        });
    }

    /// Loads a file for the viewer.
    ///
    /// Normally the text arrives first and syntax colors follow in a second
    /// event, so opening a file is never held up by highlighting. With
    /// `complete` set, a single event carries both - used when reloading a file
    /// that is already on screen, so it does not flash uncolored.
    pub fn load_file(&mut self, rel: &str, complete: bool) -> u64 {
        let token = self.token();
        self.file_generation.store(token, Ordering::Relaxed);
        let generation = self.file_generation.clone();
        let outbox = self.outbox.clone();
        let (path, rel) = (self.root.join(rel), rel.to_owned());
        thread::spawn(move || {
            let mut file = document::load(&path, &rel);
            let size = file.size;
            if complete {
                if let Body::Text(doc) = &mut file.body {
                    doc.highlights =
                        document::highlight(&doc.lines, &rel, size, &generation, token);
                }
                outbox.send(Event::File { token, file });
                return;
            }
            let lines = match &file.body {
                Body::Text(doc) if document::can_highlight(size) => Some(doc.lines.clone()),
                _ => None,
            };
            outbox.send(Event::File { token, file });
            if let Some(lines) = lines
                && let Some(highlights) =
                    document::highlight(&lines, &rel, size, &generation, token)
            {
                outbox.send(Event::Highlights { token, highlights });
            }
        });
        token
    }
}

/// Searches each scope in turn, with paths from the folder, stopping once
/// there are as many matches as anyone reads.
fn search_scopes(
    scopes: &[Scope],
    query: &str,
    options: SearchOptions,
    cancelled: &dyn Fn() -> bool,
) -> Result<SearchResults, String> {
    let mut all = SearchResults::default();
    let mut first_error = None;
    for scope in scopes {
        if cancelled() {
            break;
        }
        if all.total >= git::MAX_MATCHES {
            all.truncated = true;
            break;
        }
        match git::search(&scope.root, scope.is_git, query, options, cancelled) {
            Ok(found) => {
                all.total += found.total;
                all.truncated |= found.truncated;
                all.files.extend(found.files.into_iter().map(|mut file| {
                    file.path = repos::join(&scope.prefix, &file.path);
                    file
                }));
            }
            // A bad pattern fails the same way everywhere: say so once.
            Err(e) => {
                first_error.get_or_insert(e);
            }
        }
    }
    match first_error {
        Some(e) if all.total == 0 => Err(e),
        _ => Ok(all),
    }
}

fn run_action(root: &Path, action: &Action) -> Result<(), String> {
    match action {
        Action::Stage(paths) => git::stage(root, paths),
        Action::Unstage(paths) => git::unstage(root, paths),
        Action::StageAll => git::stage_all(root),
        Action::UnstageAll => git::unstage_all(root),
        Action::Discard(change) => git::discard(root, change),
        Action::DiscardAll => git::discard_all(root),
        Action::Commit(message) => git::commit(root, message),
        Action::Amend(message) => git::amend(root, message),
        Action::CommitAll(message) => {
            git::stage_all(root).and_then(|()| git::commit(root, message))
        }
        Action::AmendAll(message) => git::stage_all(root).and_then(|()| git::amend(root, message)),
        Action::UndoCommit => git::undo_commit(root),
        Action::Stash => git::stash_push(root),
        Action::StashApply(index) => git::stash_apply(root, *index),
        Action::StashPop(index) => git::stash_pop(root, *index),
        Action::StashDrop(index) => git::stash_drop(root, *index),
        Action::Switch(name) => git::switch_branch(root, name),
        Action::Track(remote_branch) => git::track_branch(root, remote_branch),
        Action::CreateBranch(name) => git::create_branch(root, name),
        Action::Fetch => git::fetch(root),
        Action::Pull => git::pull(root),
        Action::Push { has_upstream } => git::push(root, *has_upstream),
    }
}

struct GitThread {
    root: PathBuf,
    is_git: bool,
    /// Find out whether the repository is on GitHub when starting.
    github: bool,
    /// What the last look for repositories found.
    last_scan: Option<Found>,
    outbox: Outbox,
    shared: Arc<Shared>,
    /// What the UI was last told, so polling can stay quiet when nothing moved.
    last_status: Option<Result<Status, String>>,
    last_diff: Option<(u64, Result<Diff, String>)>,
    last_refs: Option<Refs>,
    log_cache: LogCache,
    polls: u32,
    last_fetch: Option<Instant>,
}

impl GitThread {
    fn run(mut self, jobs: &Receiver<Job>) {
        if self.is_git {
            if self.github {
                self.outbox
                    .send(Event::GitHub(git::github_slug(&self.root)));
            }
            if self.selected() {
                self.send_refs(true);
            }
        } else {
            // Grammars take a moment to load; do it before anyone is waiting on them.
            thread::spawn(document::warm_up);
        }

        let mut next_poll = Instant::now() + POLL_INTERVAL;
        loop {
            let wait = next_poll.saturating_duration_since(Instant::now());
            match jobs.recv_timeout(wait) {
                Ok(job) => self.handle(job),
                Err(RecvTimeoutError::Timeout) => {
                    if self.shared.active.load(Ordering::Relaxed) {
                        self.poll();
                    }
                    next_poll = Instant::now() + POLL_INTERVAL;
                }
                // The UI dropped this repository.
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn handle(&mut self, job: Job) {
        match job {
            Job::Refresh => {
                self.send_status(true);
                if self.selected() {
                    self.send_refs(true);
                }
            }
            Job::Scan => self.scan(true),
            Job::Diff {
                change,
                staged,
                token,
            } => self.send_diff(&change, staged, token, true),
            Job::Commit { hash, token } => {
                let result =
                    git::show_commit(&self.root, &hash).map(|(message, patch)| CommitDetail {
                        message,
                        files: diff::parse_files(&patch),
                    });
                self.outbox.send(Event::Commit { token, result });
            }
            Job::CommitInfo(hash) => {
                let result = git::commit_info(&self.root, &hash);
                self.outbox.send(Event::CommitInfo { hash, result });
            }
            Job::Act(action) => {
                let result = run_action(&self.root, &action);
                let refs_changed = matches!(
                    action,
                    Action::Commit(_)
                        | Action::Fetch
                        | Action::Pull
                        | Action::Push { .. }
                        | Action::Amend(_)
                        | Action::CommitAll(_)
                        | Action::AmendAll(_)
                        | Action::UndoCommit
                        | Action::Stash
                        | Action::StashApply(_)
                        | Action::StashPop(_)
                        | Action::StashDrop(_)
                        | Action::Switch(_)
                        | Action::Track(_)
                        | Action::CreateBranch(_)
                );
                self.outbox.send(Event::ActionDone { action, result });
                self.send_status(true);
                if refs_changed {
                    self.send_refs(true);
                }
            }
        }
    }

    fn selected(&self) -> bool {
        self.shared.selected.load(Ordering::Relaxed)
    }

    /// Looks for repositories in the folder, reporting what it finds when
    /// that changed (or always, when `force`d).
    fn scan(&mut self, force: bool) {
        let scan = match self.shared.scan.lock() {
            Ok(scan) => *scan,
            Err(_) => None,
        };
        let Some(scan) = scan else { return };
        let found = repos::find(&self.root, scan);
        if force || self.last_scan.as_ref() != Some(&found) {
            self.last_scan = Some(found.clone());
            self.outbox.send(Event::Repos(found));
        }
    }

    /// Looks for changes made outside the app and reports only real ones.
    fn poll(&mut self) {
        self.polls += 1;
        if !self.is_git && self.polls.is_multiple_of(SCAN_EVERY) {
            self.scan(false);
        }
        self.fetch_if_due();
        // A fetch that just landed may have moved branches and ahead/behind.
        let fetched = self.shared.fetched.swap(false, Ordering::Relaxed);
        let selected = self.selected();
        if fetched || selected || self.polls.is_multiple_of(BACKGROUND_EVERY) {
            self.send_status(fetched);
        }
        if selected && (fetched || self.polls.is_multiple_of(REFS_EVERY)) {
            self.send_refs(false);
        }

        let watch = match self.shared.watch.lock() {
            Ok(watch) => watch.clone(),
            Err(_) => return,
        };
        match watch {
            Watch::Nothing => {}
            Watch::File { rel, stamp } => {
                let now = document::file_stamp(&self.root.join(&rel));
                if now != stamp {
                    // Remember the new stamp so the change is reported once.
                    if let Ok(mut current) = self.shared.watch.lock()
                        && let Watch::File {
                            rel: current_rel,
                            stamp,
                        } = &mut *current
                        && *current_rel == rel
                    {
                        *stamp = now;
                    }
                    self.outbox.send(Event::FileChanged { rel });
                }
            }
            Watch::Diff {
                change,
                staged,
                token,
            } => self.send_diff(&change, staged, token, false),
        }
    }

    /// Starts a quiet fetch when automatic fetching is on and one is due.
    fn fetch_if_due(&mut self) {
        let shared = &self.shared;
        let due = self
            .last_fetch
            .is_none_or(|at| at.elapsed() >= FETCH_INTERVAL);
        if !self.is_git
            || !due
            || !shared.auto_fetch.load(Ordering::Relaxed)
            || shared.fetching.load(Ordering::Relaxed)
        {
            return;
        }
        // With many repositories, a few fetch at a time; the rest get their
        // turn on a later poll.
        if FETCHES.fetch_add(1, Ordering::AcqRel) >= MAX_FETCHES {
            FETCHES.fetch_sub(1, Ordering::AcqRel);
            return;
        }
        shared.fetching.store(true, Ordering::Relaxed);
        self.last_fetch = Some(Instant::now());
        let (root, shared) = (self.root.clone(), self.shared.clone());
        thread::spawn(move || {
            // Failures (offline, no remote, needs a login) are not worth a message.
            let ok = git::fetch_in_background(&root).is_ok();
            shared.fetched.store(ok, Ordering::Relaxed);
            shared.fetching.store(false, Ordering::Relaxed);
            FETCHES.fetch_sub(1, Ordering::AcqRel);
        });
    }

    fn send_refs(&mut self, force: bool) {
        if !self.is_git {
            return;
        }
        let refs = read_refs(&self.root, &mut self.log_cache);
        if force || self.last_refs.as_ref() != Some(&refs) {
            self.last_refs = Some(refs.clone());
            self.outbox.send(Event::Refs(refs));
        }
    }

    fn send_status(&mut self, force: bool) {
        if !self.is_git {
            return;
        }
        let status = git::status(&self.root);
        if force || self.last_status.as_ref() != Some(&status) {
            self.last_status = Some(status.clone());
            self.outbox.send(Event::Status(status));
        }
    }

    fn send_diff(&mut self, change: &Change, staged: bool, token: u64, force: bool) {
        let result = git::diff(&self.root, change, staged).map(|raw| diff::parse(&raw));
        let unchanged = self
            .last_diff
            .as_ref()
            .is_some_and(|(last_token, last)| *last_token == token && *last == result);
        if force || !unchanged {
            self.last_diff = Some((token, result.clone()));
            self.outbox.send(Event::Diff { token, result });
        }
    }
}
