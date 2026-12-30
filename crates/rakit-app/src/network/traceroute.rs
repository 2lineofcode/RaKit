mod history;
mod render;
mod report;
mod rows;
use super::{
    HostTool,
    formatting::timestamp,
    host_input::{HostInput, Submit},
    ui::{self, Col, Tone},
};
use crate::{
    icons::icon,
    prefs::{Prefs, ui_text},
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::Escape;
use rakit_core::{
    DataDir,
    i18n::{t, tf, translate},
    theme::Theme,
};
use rakit_network::traceroute::{self, HistoryEntry, Hop, Options, Snapshot};
use report::*;
use std::{
    cell::Cell,
    collections::BTreeSet,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Current,
    History,
    Saved(i64),
}

pub(super) struct TraceroutePane {
    toasts: crate::ui::Toasts,
    data: DataDir,
    input: Option<Entity<HostInput>>,
    deleting: Option<i64>,
    copied: Option<String>,
    pending_focus: Cell<bool>,
    completion: Option<async_channel::Receiver<()>>,
    page: Page,
    expanded: Option<u8>,
    snapshot: Snapshot,
    visible: bool,
    live: Option<Arc<Mutex<Snapshot>>>,
    polling: Option<Task<()>>,
    cancel: Option<Arc<AtomicBool>>,
    pending_host: Option<String>,
    history: Vec<HistoryEntry>,
    history_dirty: bool,
    error: Option<String>,
    busy: bool,
}

impl Drop for TraceroutePane {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Release);
        }
    }
}

impl TraceroutePane {
    pub(super) fn new(data: DataDir, cx: &mut Context<Self>) -> Self {
        cx.on_app_quit(|pane, _| {
            if let Some(cancel) = &pane.cancel {
                cancel.store(true, Ordering::Release);
            }
            let completion = pane.completion.clone();
            async move {
                if let Some(completion) = completion {
                    let _ = completion.recv().await;
                }
            }
        })
        .detach();
        Self {
            toasts: Default::default(),
            data,
            input: None,
            deleting: None,
            copied: None,
            pending_focus: Cell::new(false),
            completion: None,
            page: Page::Current,
            expanded: None,
            snapshot: Snapshot::default(),
            visible: false,
            live: None,
            polling: None,
            cancel: None,
            pending_host: None,
            history: vec![],
            history_dirty: true,
            error: None,
            busy: false,
        }
    }

    pub(super) fn reload_history(&mut self, cx: &mut Context<Self>) {
        self.history_dirty = true;
        if self.visible && self.page == Page::History {
            self.load_history(cx);
        }
    }

    fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.copied = None;
        self.deleting = None;
        self.expanded = None;
        self.error = None;
        if page == Page::History {
            self.history_dirty = true;
            self.load_history(cx);
        }
        cx.notify();
    }

    fn start(&mut self, host: String, cx: &mut Context<Self>) {
        if self.cancel.is_some() || self.busy {
            return;
        }
        let host = match traceroute::validate_host(&host) {
            Ok(host) => host,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        self.show(Page::Current, cx);
        self.snapshot = Snapshot {
            status: "resolving".into(),
            host: host.clone(),
            ..Snapshot::default()
        };
        let live = Arc::new(Mutex::new(self.snapshot.clone()));
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        let data = self.data.clone();
        let live_worker = live.clone();
        self.live = Some(live);
        let (complete, completion) = async_channel::bounded(1);
        self.completion = Some(completion);
        let job = cx.background_spawn(async move {
            let options = Options::load(&data);
            let result = traceroute::run(&data, &host, options, &cancel, &live_worker);
            drop(complete);
            result
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |pane, cx| {
                pane.cancel = None;
                pane.completion = None;
                pane.live = None;
                pane.polling = None;
                match result {
                    Ok(snapshot) => {
                        if snapshot.history_id.is_some() {
                            pane.history_dirty = true;
                            if pane.page == Page::History {
                                pane.load_history(cx);
                            }
                        }
                        pane.snapshot = snapshot;
                    }
                    Err(error) => pane.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        self.poll(cx);
        cx.notify();
    }

    pub(super) fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if visible {
            self.poll(cx);
            if self.page == Page::History {
                self.history_dirty = true;
                self.load_history(cx);
            }
        } else {
            self.polling = None;
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        let Some(live) = self
            .live
            .clone()
            .filter(|_| self.visible && self.polling.is_none())
        else {
            return;
        };
        self.polling = Some(cx.spawn(async move |this, cx| {
            loop {
                let snapshot = live.lock().unwrap().clone();
                if this
                    .update(cx, |pane, cx| {
                        if pane.snapshot.status != snapshot.status
                            || pane.snapshot.hops.len() != snapshot.hops.len()
                        {
                            pane.snapshot = snapshot;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            }
        }));
    }

    fn start_input(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Current
            && let Some(input) = &self.input
        {
            let host = input.read(cx).value(cx);
            self.start(host, cx);
        }
    }
}

const HOPS: [(&str, Col, bool); 4] = [
    ("Hop", Col::Flex(10.), false),
    ("Router", Col::Flex(40.), false),
    ("Latency", Col::Flex(35.), false),
    ("Replies", Col::Flex(15.), false),
];

const HISTORY: [(&str, Col, bool); 5] = [
    ("Host", Col::Flex(30.), false),
    ("Date", Col::Flex(24.), false),
    ("Hops", Col::Flex(9.), false),
    ("Status", Col::Flex(31.), false),
    ("", Col::Fixed(40.), false),
];

impl TraceroutePane {
    fn host(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<HostInput> {
        if let Some(host) = &self.input {
            return host.clone();
        }
        let data = self.data.clone();
        let host = cx.new(|cx| HostInput::new(data, window, cx));
        cx.subscribe(&host, |pane, _, _: &Submit, cx| pane.start_input(cx))
            .detach();
        cx.observe(&host, |_, _, cx| cx.notify()).detach();
        self.input = Some(host.clone());
        host
    }

    pub(super) fn offer_host(
        &mut self,
        address: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(address) = traceroute::validate_host(address) else {
            return;
        };
        self.show(Page::Current, cx);
        let host = self.host(window, cx);
        let current = host.read(cx).value(cx);
        if self.cancel.is_none()
            && (current.trim().is_empty() || current.eq_ignore_ascii_case(&address))
        {
            host.update(cx, |host, cx| host.set(address, window, cx));
            self.pending_host = None;
        } else {
            self.pending_host = Some(address);
        }
        self.focus(window, cx);
        cx.notify();
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        if self.page != Page::Current {
            return;
        }
        if let Some(host) = &self.input {
            host.clone().update(cx, |host, cx| host.focus(window, cx));
        } else {
            self.pending_focus.set(true);
        }
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Release);
        }
        cx.notify();
    }

    fn escape(&mut self, _: &Escape, _: &mut Window, cx: &mut Context<Self>) {
        if self.deleting.take().is_some() {
            self.error = None;
            cx.notify();
        } else {
            cx.propagate();
        }
    }
}
