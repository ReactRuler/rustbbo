use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::poll_fn;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

use ahash::AHashMap;
use framework::FRAME_HEADER;
use proto::messages::{
    FloorObject, NotificationDialog, Outgoing, WiredDefinition, WiredKind, WiredVariablesDiffs, parse_wired_definition,
    parse_wired_validation_error,
};
use proto::wire::{Reader, WireResult, Writer};

use super::journal::trouble;
use super::look::RoomLook;

const CATCH_UP_MS: f64 = 50.0;
const PLACEMENT: &str = "placement";
const ROOM_IS_FULL: &str = "max_furni";
const LOOKS_IN_A_FRAME: usize = 4;
const HELD: [&str; 6] = ["MoveObject", "PickupObject", "PlaceObject", "BuildersClubPlaceRoomItem", "UseFurniture", "Open"];

pub type Message = (&'static str, Vec<u8>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Added {
    pub id: i32,
    pub type_id: i32,
    pub at: (i32, i32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    Well,
    Refused(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub id: String,
    pub name: String,
    pub kind: i32,
}

#[derive(Default)]
pub struct Heard {
    pub added: VecDeque<Added>,
    pub saved: Option<Saved>,
    pub variables: Vec<Named>,
    pub has_all_variables: bool,
    pub definitions: AHashMap<i32, WiredDefinition>,
    pub refusals: Vec<String>,
    pub notices: Vec<String>,
    pub is_full: bool,
}

#[derive(Default)]
struct Desk {
    now: f64,
    due: f64,
    look: Option<Rc<RoomLook>>,
    wants_look: bool,
    outgoing: Vec<Message>,
    farewell: Vec<Message>,
    heard: Heard,
    line: String,
    notes: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Hand(Rc<RefCell<Desk>>);

pub fn written(write: impl FnOnce(&mut Writer)) -> Vec<u8> {
    let mut buffer = Vec::new();
    let mut writer = Writer::begin(&mut buffer, 0);
    write(&mut writer);
    writer.finish();
    buffer.split_off(FRAME_HEADER)
}

impl Hand {
    pub fn send(&self, name: &'static str, write: impl FnOnce(&mut Writer)) {
        self.0.borrow_mut().outgoing.push((name, written(write)));
    }

    pub fn post<M: Outgoing>(&self, message: &M) {
        self.send(M::NAME, |w| message.write(w));
    }

    pub fn say(&self, line: impl Into<String>) {
        self.0.borrow_mut().line = line.into();
    }

    pub fn note(&self, line: impl Into<String>) {
        self.0.borrow_mut().notes.push(line.into());
    }

    pub fn warn(&self, line: impl AsRef<str>) {
        self.note(trouble(line.as_ref()));
    }

    pub fn leave_with(&self, farewell: Vec<Message>) {
        self.0.borrow_mut().farewell = farewell;
    }

    pub fn heard<R>(&self, read: impl FnOnce(&mut Heard) -> R) -> R {
        read(&mut self.0.borrow_mut().heard)
    }

    pub fn now(&self) -> f64 {
        self.0.borrow().now
    }

    pub async fn sleep(&self, ms: f64) {
        let due = {
            let mut desk = self.0.borrow_mut();
            desk.due = desk.due.max(desk.now - CATCH_UP_MS) + ms;
            desk.due
        };
        poll_fn(|_| if self.now() >= due { Poll::Ready(()) } else { Poll::Pending }).await;
    }

    pub async fn hear<R>(&self, patience_ms: f64, mut check: impl FnMut(&mut Heard) -> Option<R>) -> Option<R> {
        let end = self.now() + patience_ms;
        poll_fn(|_| match self.heard(&mut check) {
            Some(found) => Poll::Ready(Some(found)),
            None if self.now() >= end => Poll::Ready(None),
            None => Poll::Pending,
        })
        .await
    }

    pub async fn look(&self) -> Rc<RoomLook> {
        {
            let mut desk = self.0.borrow_mut();
            (desk.look, desk.wants_look) = (None, true);
        }
        poll_fn(|_| self.0.borrow_mut().look.take().map_or(Poll::Pending, Poll::Ready)).await
    }
}

type Work<T> = Pin<Box<dyn Future<Output = T>>>;

pub struct Job<T> {
    hand: Hand,
    work: Work<T>,
    own: VecDeque<Message>,
}

impl<T> Job<T> {
    pub fn new<W: Future<Output = T> + 'static>(work: impl FnOnce(Hand) -> W) -> Self {
        let hand = Hand::default();
        Self { work: Box::pin(work(hand.clone())), hand, own: VecDeque::new() }
    }

    pub fn step(&mut self, now: f64, look: impl Fn() -> RoomLook) -> Poll<T> {
        self.hand.0.borrow_mut().now = now;
        for _ in 0..LOOKS_IN_A_FRAME {
            if let Poll::Ready(done) = self.work.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
                return Poll::Ready(done);
            }
            let mut desk = self.hand.0.borrow_mut();
            if !std::mem::take(&mut desk.wants_look) {
                break;
            }
            desk.look = Some(Rc::new(look()));
        }
        Poll::Pending
    }

    pub fn take_outgoing(&mut self) -> Vec<Message> {
        let outgoing = std::mem::take(&mut self.hand.0.borrow_mut().outgoing);
        self.own.extend(outgoing.iter().filter(|(name, _)| HELD.contains(name)).cloned());
        outgoing
    }

    pub fn take_farewell(&mut self) -> Vec<Message> {
        std::mem::take(&mut self.hand.0.borrow_mut().farewell)
    }

    pub fn line(&self) -> String {
        self.hand.0.borrow().line.clone()
    }

    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.hand.0.borrow_mut().notes)
    }

    pub fn admits(&mut self, name: &str, body: &[u8]) -> bool {
        if !HELD.contains(&name) {
            return true;
        }
        let Some(index) = self.own.iter().position(|(own, sent)| *own == name && sent == body) else { return false };
        self.own.drain(..=index);
        true
    }

    pub fn hear(&self, name: &str, body: &[u8]) -> bool {
        self.hand.heard(|heard| heard.take(name, &mut Reader::new(body))).unwrap_or_else(|e| {
            log::warn!("{name}: {e}");
            true
        })
    }
}

impl Heard {
    fn take(&mut self, name: &str, r: &mut Reader) -> WireResult<bool> {
        if let Some(kind) = WiredKind::from_event(name) {
            let definition = parse_wired_definition(r, kind)?;
            self.definitions.insert(definition.id, definition);
            return Ok(false);
        }
        match name {
            "ObjectAdd" => {
                let object = FloorObject::parse_added(r)?;
                self.added.push_back(Added { id: object.id, type_id: object.type_id, at: (object.x, object.y) });
            }
            "NotificationDialog" => {
                let dialog = NotificationDialog::parse(r)?;
                let told: Vec<_> = dialog.parameters.iter().map(|(key, value)| format!("{key}={value}")).collect();
                let told = format!("{} {}", dialog.kind, told.join(" "));
                if !dialog.kind.contains(PLACEMENT) {
                    self.notices.push(told);
                    return Ok(true);
                }
                self.is_full |= told.contains(ROOM_IS_FULL);
                self.refusals.push(told);
                return Ok(false);
            }
            "WiredSaveSuccess" => {
                self.saved = Some(Saved::Well);
                return Ok(false);
            }
            "WiredValidationError" => {
                self.saved = Some(Saved::Refused(parse_wired_validation_error(r)?.localization_key));
                return Ok(false);
            }
            "WiredAllVariablesDiffs" => {
                let diffs = WiredVariablesDiffs::parse(r)?;
                let named = |variable: &proto::messages::WiredVariable| Named {
                    id: variable.id.clone(),
                    name: variable.name.clone(),
                    kind: variable.variable_type,
                };
                self.variables.extend(diffs.added_or_updated.iter().map(|(variable, _)| named(variable)));
                self.has_all_variables |= diffs.is_last_chunk;
            }
            _ => {}
        }
        Ok(true)
    }
}

impl Hand {
    pub async fn ask_variables(&self, patience_ms: f64) -> Option<Vec<Named>> {
        self.heard(|heard| (heard.variables, heard.has_all_variables) = (Vec::new(), false));
        self.send("WiredGetAllVariablesDiffs", |w| proto::messages::write_variable_hashes(w, std::iter::empty()));
        self.hear(patience_ms, |heard| heard.has_all_variables.then(|| heard.variables.clone())).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_sleeps_by_the_clock_and_catches_up_a_slow_frame() {
        let mut job = Job::new(|hand| async move {
            for id in 0..3 {
                hand.send("Open", |w| {
                    w.int(id);
                });
                hand.sleep(20.0).await;
            }
        });
        let sent = |job: &mut Job<()>, now| {
            let _ = job.step(now, RoomLook::default);
            job.take_outgoing().len()
        };
        assert_eq!([0.0, 10.0, 20.0, 39.0].map(|now| sent(&mut job, now)), [1, 0, 1, 0]);
        assert!(job.step(60.0, RoomLook::default).is_ready(), "the third one and its sleep fit in the slow frame");
        assert_eq!(job.take_outgoing().len(), 1);
    }

    #[test]
    fn only_the_moves_of_the_script_are_let_through() {
        let mut job = Job::new(|hand| async move {
            hand.send("Open", |w| {
                w.int(7);
            });
        });
        let _ = job.step(0.0, RoomLook::default);
        let sent = job.take_outgoing();
        assert!(!job.admits("Open", &[0, 0, 0, 9]) && job.admits("Chat", &[]));
        assert!(job.admits("Open", &sent[0].1) && !job.admits("Open", &sent[0].1));
    }

    #[test]
    fn a_message_that_never_left_does_not_hold_the_next_ones() {
        let mut job = Job::new(|hand| async move {
            for id in 0..2 {
                hand.send("Open", |w| {
                    w.int(id);
                });
            }
        });
        let _ = job.step(0.0, RoomLook::default);
        let sent = job.take_outgoing();
        assert!(job.admits("Open", &sent[1].1) && !job.admits("Open", &sent[0].1));
    }
}
