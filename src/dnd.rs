//! Dragging files between Stowage and other programs on Wayland. The window library only does
//! this on X11, so this listens on the same connection for the parts it leaves out.

use crate::clipboard;
use eframe::egui::{Pos2, pos2};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use rustix::event::{PollFd, PollFlags, poll};
use std::collections::HashMap;
use std::io::Write;
use std::os::fd::{AsFd, OwnedFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::{wl_data_device, wl_data_offer, wl_data_source, wl_pointer, wl_registry, wl_seat, wl_surface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};

#[derive(Debug)]
pub enum Event {
    /// Files are being held over the window, here.
    Over(Pos2),
    Left,
    Dropped(Vec<PathBuf>, Pos2),
    /// A drag that started here has ended, wherever that was.
    Ended,
}

pub struct Dnd {
    conn: Connection,
    queue: QueueHandle<State>,
    manager: WlDataDeviceManager,
    device: wl_data_device::WlDataDevice,
    surface: wl_surface::WlSurface,
    serial: Arc<AtomicU32>,
    pub events: mpsc::Receiver<Event>,
    stop: Option<OwnedFd>,
    thread: Option<std::thread::JoinHandle<()>>,
}

struct State {
    conn: Connection,
    serial: Arc<AtomicU32>,
    pointer: Option<wl_pointer::WlPointer>,
    /// Offers with files in them.
    offers: HashMap<ObjectId, Arc<AtomicBool>>,
    over: Option<wl_data_offer::WlDataOffer>,
    at: Pos2,
    out: mpsc::Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl State {
    fn send(&self, e: Event) {
        let _ = self.out.send(e);
        (self.wake)();
    }
}

impl Dnd {
    /// `None` on X11, where the window library handles files itself.
    pub fn new(window: &(impl HasDisplayHandle + HasWindowHandle), wake: impl Fn() + Send + Sync + 'static) -> Option<Dnd> {
        let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else { return None };
        let RawWindowHandle::Wayland(surface) = window.window_handle().ok()?.as_raw() else { return None };
        // SAFETY: both come from the open window. `Drop` ends our thread, and the app drops this
        // before its window closes, so neither is used after that.
        let (conn, surface) = unsafe {
            let conn = Connection::from_backend(Backend::from_foreign_display(display.display.as_ptr().cast()));
            let id = ObjectId::from_ptr(wl_surface::WlSurface::interface(), surface.surface.as_ptr().cast()).ok()?;
            let surface = wl_surface::WlSurface::from_id(&conn, id).ok()?;
            (conn, surface)
        };
        let (globals, queue) = registry_queue_init::<State>(&conn).ok()?;
        let qh = queue.handle();
        let manager: WlDataDeviceManager = globals.bind(&qh, 3..=3, ()).ok()?;
        let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=5, ()).ok()?;
        let device = manager.get_data_device(&seat, &qh, ());
        let (out, events) = mpsc::channel();
        let serial = Arc::new(AtomicU32::new(0));
        let state = State {
            conn: conn.clone(),
            serial: serial.clone(),
            pointer: None,
            offers: HashMap::new(),
            over: None,
            at: Pos2::ZERO,
            out,
            wake: Arc::new(wake),
        };
        let (woken, stop) = rustix::pipe::pipe().ok()?;
        let thread = std::thread::spawn(move || listen(queue, state, &woken));
        Some(Dnd { conn, queue: qh, manager, device, surface, serial, events, stop: Some(stop), thread: Some(thread) })
    }

    /// Hands a drag over to the system. Only works while the mouse button is still down.
    pub fn start(&self, files: &[PathBuf]) {
        let source = self.manager.create_data_source(&self.queue, files.to_vec());
        source.offer(clipboard::URIS.into());
        source.offer("text/plain".into());
        source.set_actions(DndAction::Copy | DndAction::Move);
        self.device.start_drag(Some(&source), &self.surface, None, self.serial.load(Ordering::Relaxed));
        let _ = self.conn.flush();
    }
}

impl Drop for Dnd {
    fn drop(&mut self) {
        self.stop = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Handles events until the other end of `stop` closes.
fn listen(mut queue: EventQueue<State>, mut state: State, stop: &OwnedFd) {
    loop {
        if queue.dispatch_pending(&mut state).is_err() || state.conn.flush().is_err() {
            return;
        }
        let Some(read) = queue.prepare_read() else { continue };
        let fd = read.connection_fd();
        let mut fds = [PollFd::new(&fd, PollFlags::IN), PollFd::new(stop, PollFlags::IN)];
        let waited = poll(&mut fds, None);
        if waited.is_err_and(|e| e != rustix::io::Errno::INTR) || !fds[1].revents().is_empty() {
            return;
        }
        // Losing a race for the data to the window's own thread is fine.
        let _ = read.read();
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(State: WlDataDeviceManager);

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(s: &mut Self, seat: &wl_seat::WlSeat, e: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = e {
            // A mouse that comes back after being unplugged is a new one.
            if !c.contains(wl_seat::Capability::Pointer) {
                if let Some(old) = s.pointer.take().filter(|p| p.version() >= 3) {
                    old.release();
                }
            } else if s.pointer.is_none() {
                s.pointer = Some(seat.get_pointer(qh, ()));
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(s: &mut Self, _: &wl_pointer::WlPointer, e: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        // The system only allows a drag for the press that began it.
        if let wl_pointer::Event::Button { serial, state: WEnum::Value(wl_pointer::ButtonState::Pressed), .. } = e {
            s.serial.store(serial, Ordering::Relaxed);
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for State {
    fn event(s: &mut Self, _: &wl_data_device::WlDataDevice, e: wl_data_device::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wl_data_device::Event as E;
        let place = |x: f64, y: f64| pos2(x as f32, y as f32);
        match e {
            E::Enter { serial, x, y, id: Some(offer), .. } if s.offers.contains_key(&offer.id()) => {
                offer.accept(serial, Some(clipboard::URIS.into()));
                offer.set_actions(DndAction::Copy | DndAction::Move, DndAction::Copy);
                s.over = Some(offer);
                s.at = place(x, y);
                s.send(Event::Over(s.at));
            }
            E::Motion { x, y, .. } if s.over.is_some() => {
                s.at = place(x, y);
                s.send(Event::Over(s.at));
            }
            E::Leave => {
                if let Some(o) = s.over.take() {
                    s.offers.remove(&o.id());
                    o.destroy();
                }
                s.send(Event::Left);
            }
            E::Drop => {
                let Some(offer) = s.over.take() else { return };
                let agreed = s.offers.remove(&offer.id()).is_some_and(|a| a.load(Ordering::Relaxed));
                let Ok((read, write)) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC) else { return };
                offer.receive(clipboard::URIS.into(), write.as_fd());
                let (conn, out, wake, at) = (s.conn.clone(), s.out.clone(), s.wake.clone(), s.at);
                let _ = conn.flush();
                drop(write);
                std::thread::spawn(move || {
                    let files = clipboard::read_some(std::fs::File::from(read)).and_then(|b| clipboard::paths_in(&String::from_utf8_lossy(&b)));
                    // Finishing a drag that was never agreed on is an error that would close the window.
                    if agreed {
                        offer.finish();
                    }
                    offer.destroy();
                    let _ = conn.flush();
                    let _ = out.send(files.map_or(Event::Left, |f| Event::Dropped(f, at)));
                    wake();
                });
            }
            // Clipboard contents, which the window library deals with.
            E::Selection { id: Some(offer) } => {
                s.offers.remove(&offer.id());
                offer.destroy();
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(State, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, Arc::new(AtomicBool::new(false)))
    ]);
}

impl Dispatch<wl_data_offer::WlDataOffer, Arc<AtomicBool>> for State {
    fn event(
        s: &mut Self,
        offer: &wl_data_offer::WlDataOffer,
        e: wl_data_offer::Event,
        agreed: &Arc<AtomicBool>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            wl_data_offer::Event::Offer { mime_type } if mime_type == clipboard::URIS => {
                s.offers.insert(offer.id(), agreed.clone());
            }
            wl_data_offer::Event::Action { dnd_action } => {
                agreed.store(matches!(dnd_action, WEnum::Value(a) if !a.is_empty()), Ordering::Relaxed);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_data_source::WlDataSource, Vec<PathBuf>> for State {
    fn event(
        s: &mut Self,
        source: &wl_data_source::WlDataSource,
        e: wl_data_source::Event,
        files: &Vec<PathBuf>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            wl_data_source::Event::Send { mime_type, fd } => {
                let text = if mime_type == clipboard::URIS {
                    clipboard::uri_list(files)
                } else {
                    files.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>().join("\n")
                };
                // The other program may be slow to read it.
                std::thread::spawn(move || std::fs::File::from(fd).write_all(text.as_bytes()));
            }
            wl_data_source::Event::Cancelled | wl_data_source::Event::DndFinished => {
                source.destroy();
                s.send(Event::Ended);
            }
            _ => {}
        }
    }
}
