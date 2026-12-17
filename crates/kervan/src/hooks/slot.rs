use std::sync::Arc;

use super::{Detach, Event, Hook, event};
use crate::error::HookResult;
use crate::trace;

/// One entry of a slot, in the order the builder methods were called.
pub enum SlotEntry<C> {
    Hook(Arc<dyn Hook<C>>),
    Event(Arc<dyn Event<C>>),
}

impl<C> Clone for SlotEntry<C> {
    fn clone(&self) -> Self {
        match self {
            SlotEntry::Hook(h) => SlotEntry::Hook(Arc::clone(h)),
            SlotEntry::Event(e) => SlotEntry::Event(Arc::clone(e)),
        }
    }
}

/// A named point in a handler (`before_insert`, `after_query`, ...) with its hooks and events.
pub struct Slot<C> {
    name: &'static str,
    entries: Vec<SlotEntry<C>>,
}

impl<C> Clone for Slot<C> {
    fn clone(&self) -> Self {
        Slot { name: self.name, entries: self.entries.clone() }
    }
}

impl<C> Slot<C> {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// True when a hook (not only events) runs here: hooks may change the context, events
    /// cannot.
    pub fn has_hooks(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| matches!(entry, SlotEntry::Hook(_)))
    }
}

impl<C: 'static> Slot<C> {
    /// Step labels, exactly as `run` records them.
    pub fn step_names(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|entry| match entry {
                SlotEntry::Hook(h) => trace::hook_label(self.name, h.name()),
                SlotEntry::Event(e) => trace::event_label(self.name, e.name()),
            })
            .collect()
    }

    /// The documentation of every `DocumentedMiddleware` here, in order.
    pub(crate) fn documentation(&self) -> Vec<&crate::documentation::MiddlewareDocumentation> {
        self.entries
            .iter()
            .filter_map(|entry| match entry {
                SlotEntry::Hook(hook) => hook.documentation(),
                SlotEntry::Event(_) => None,
            })
            .collect()
    }
}

impl<C: 'static> Slot<C> {
    /// The auth bindings of this slot's middlewares (`Api::build()` connects them).
    pub(crate) fn auth_bindings(&self) -> Vec<&crate::auth::middleware::Binding> {
        self.entries
            .iter()
            .filter_map(|entry| match entry {
                SlotEntry::Hook(hook) => hook.auth_binding(),
                SlotEntry::Event(_) => None,
            })
            .collect()
    }
}

impl<C: Detach> Slot<C> {
    pub fn new(name: &'static str) -> Self {
        Slot { name, entries: Vec::new() }
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn push_hook(&mut self, hook: impl Hook<C>) {
        self.entries.push(SlotEntry::Hook(Arc::new(hook)));
    }

    pub fn push_event(&mut self, event: impl Event<C>) {
        self.entries.push(SlotEntry::Event(Arc::new(event)));
    }

    /// Appends `other`'s entries after this slot's (e.g. endpoint middlewares after resource ones).
    pub fn extend(&mut self, other: &Slot<C>) {
        self.entries.extend(other.entries.iter().cloned());
    }

    /// Runs entries in order. A hook's `Err` stops the chain: later hooks and events do not start.
    pub async fn run(&self, ctx: C) -> HookResult<C> {
        self.run_recording(ctx, true).await
    }

    /// `run`, recording the steps only when `record` (a per-row slot records its first row only,
    /// so the recorded steps stay equal to `--explain`).
    pub(crate) async fn run_recording(&self, mut ctx: C, record: bool) -> HookResult<C> {
        for entry in &self.entries {
            match entry {
                SlotEntry::Hook(hook) => {
                    if record {
                        trace::step(trace::hook_label(self.name, hook.name()));
                    }
                    ctx = hook.call(ctx).await?;
                }
                SlotEntry::Event(e) => {
                    if record {
                        trace::step(trace::event_label(self.name, e.name()));
                    }
                    event::spawn(Arc::clone(e), ctx.detach());
                }
            }
        }
        Ok(ctx)
    }
}
