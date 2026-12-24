use std::io::Read;
use std::os::fd::AsFd;
use std::path::PathBuf;
use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use wayland_client::backend::Backend;
use wayland_client::protocol::{
    wl_data_device, wl_data_device_manager, wl_data_offer, wl_registry, wl_seat,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, event_created_child};

#[derive(Default)]
pub struct WaylandDndPoll {
    pub hovering: bool,
    pub hover_pos: Option<(f32, f32)>,
    pub dropped_files: Vec<PathBuf>,
    pub drop_pos: Option<(f32, f32)>,
}

struct DndState {
    hovering: bool,
    hover_pos: Option<(f32, f32)>,
    dropped_files: Vec<PathBuf>,
    drop_pos: Option<(f32, f32)>,
    manager: Option<wl_data_device_manager::WlDataDeviceManager>,
    seat: Option<wl_seat::WlSeat>,
    device: Option<wl_data_device::WlDataDevice>,
    current_offer: Option<wl_data_offer::WlDataOffer>,
    offered_mimes: Vec<String>,
    last_serial: u32,
    last_pos: (f32, f32),
}

impl DndState {
    fn chosen_mime(&self) -> Option<&str> {
        for preferred in ["text/uri-list", "text/x-moz-url", "text/plain;charset=utf-8", "text/plain"] {
            if let Some(m) = self.offered_mimes.iter().find(|m| m.as_str() == preferred) {
                return Some(m.as_str());
            }
        }
        self.offered_mimes.first().map(|s| s.as_str())
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for DndState {
    fn event(s: &mut Self, reg: &wl_registry::WlRegistry, ev: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, version } = ev {
            match interface.as_str() {
                "wl_data_device_manager" if s.manager.is_none() => s.manager = Some(reg.bind(name, version.min(3), qh, ())),
                "wl_seat" if s.seat.is_none() => s.seat = Some(reg.bind(name, version.min(7), qh, ())),
                _ => {}
            }
            if s.device.is_none()
                && let (Some(m), Some(seat)) = (&s.manager, &s.seat)
            {
                s.device = Some(m.get_data_device(seat, qh, ()));
            }
        }
    }
}

impl Dispatch<wl_data_device_manager::WlDataDeviceManager, ()> for DndState {
    fn event(_: &mut Self, _: &wl_data_device_manager::WlDataDeviceManager, _: wl_data_device_manager::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wl_seat::WlSeat, ()> for DndState {
    fn event(_: &mut Self, _: &wl_seat::WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wl_data_offer::WlDataOffer, ()> for DndState {
    fn event(s: &mut Self, _: &wl_data_offer::WlDataOffer, ev: wl_data_offer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_data_offer::Event::Offer { mime_type } = ev {
            s.offered_mimes.push(mime_type);
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for DndState {
    event_created_child!(DndState, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
    ]);

    fn event(s: &mut Self, _: &wl_data_device::WlDataDevice, ev: wl_data_device::Event, _: &(), conn: &Connection, _: &QueueHandle<Self>) {
        match ev {
            wl_data_device::Event::DataOffer { id } => {
                s.offered_mimes.clear();
                if let Some(old) = s.current_offer.replace(id) {
                    if old.id() != s.current_offer.as_ref().unwrap().id() {
                        old.destroy();
                    }
                }
            }
            wl_data_device::Event::Enter { serial, x, y, id, .. } => {
                s.last_serial = serial;
                s.last_pos = (x as f32, y as f32);
                if let Some(offer) = id {
                    let is_same = s.current_offer.as_ref().is_some_and(|cur| cur.id() == offer.id());
                    if !is_same {
                        if let Some(old) = s.current_offer.replace(offer) {
                            old.destroy();
                        }
                    }
                }
                let mime = s.chosen_mime().unwrap_or("text/uri-list").to_string();
                if let Some(ref offer) = s.current_offer {
                    offer.accept(serial, Some(mime));
                    offer.set_actions(
                        wl_data_device_manager::DndAction::Copy | wl_data_device_manager::DndAction::Move,
                        wl_data_device_manager::DndAction::Copy,
                    );
                }
                let _ = conn.flush();
                s.hovering = true;
                s.hover_pos = Some(s.last_pos);
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                s.last_pos = (x as f32, y as f32);
                s.hover_pos = Some(s.last_pos);
                let mime = s.chosen_mime().unwrap_or("text/uri-list").to_string();
                if let Some(ref offer) = s.current_offer {
                    offer.accept(s.last_serial, Some(mime));
                }
                let _ = conn.flush();
            }
            wl_data_device::Event::Leave => {
                s.hovering = false;
                s.hover_pos = None;
            }
            wl_data_device::Event::Drop => {
                let mime = s.chosen_mime().unwrap_or("text/uri-list").to_string();
                if let Some(offer) = s.current_offer.take() {
                    if let Ok((mut rx, tx)) = std::os::unix::net::UnixStream::pair() {
                        offer.receive(mime, tx.as_fd());
                        drop(tx);
                        let _ = conn.flush();
                        let mut buf = String::new();
                        let _ = rx.read_to_string(&mut buf);
                        offer.finish();
                        let _ = conn.flush();
                        s.hovering = false;
                        s.drop_pos = Some(s.last_pos);
                        s.dropped_files.extend(
                            buf.lines()
                                .map(str::trim)
                                .filter(|l| !l.is_empty() && !l.starts_with("#"))
                                .map(|u| PathBuf::from(crate::decode_file_uri(u))),
                        );
                    }
                    offer.destroy();
                }
                s.offered_mimes.clear();
            }
            _ => {}
        }
    }
}

pub struct WaylandDnd {
    conn: Connection,
    queue: EventQueue<DndState>,
    state: DndState,
}

impl WaylandDnd {
    pub fn from_creation_context(cc: &eframe::CreationContext<'_>) -> Option<Self> {
        let RawDisplayHandle::Wayland(wl) = cc.display_handle().ok()?.as_raw() else { return None; };
        let backend = unsafe { Backend::from_foreign_display(wl.display.as_ptr() as *mut _) };
        let conn = Connection::from_backend(backend);
        let mut queue = conn.new_event_queue();
        let qh = queue.handle();
        let _ = conn.display().get_registry(&qh, ());
        let mut state = DndState {
            hovering: false, hover_pos: None, dropped_files: Vec::new(), drop_pos: None,
            manager: None, seat: None, device: None, current_offer: None,
            offered_mimes: Vec::new(), last_serial: 0, last_pos: (0.0, 0.0),
        };
        let _ = queue.dispatch_pending(&mut state);
        Some(Self { conn, queue, state })
    }

    pub fn poll(&mut self) -> WaylandDndPoll {
        let _ = self.conn.flush();
        let _ = self.queue.dispatch_pending(&mut self.state);
        WaylandDndPoll {
            hovering: self.state.hovering,
            hover_pos: self.state.hover_pos,
            dropped_files: std::mem::take(&mut self.state.dropped_files),
            drop_pos: self.state.drop_pos.take(),
        }
    }
}
