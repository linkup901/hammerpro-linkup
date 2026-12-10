//! CSEET: Settings > Compile > Workers: this PC, other PCs of the network, cloud machines.

use std::path::PathBuf;
use std::sync::Mutex;

use egui::{RichText, Ui};
use hp_app::settings::{CompileSettings, LanWorker, WorkerSettings};
use hp_app::{t, tf, theme};
use hp_workers::status::{self, State};

static FOUND: Mutex<Option<Vec<hp_workers::discovery::Found>>> = Mutex::new(None);
static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn state_text(s: State) -> (&'static str, egui::Color32) {
    match s {
        State::Online => (t!("compile.workers.state_online"), theme::success()),
        State::Busy => (t!("compile.workers.state_busy"), theme::warning()),
        State::Offline => (t!("compile.workers.state_offline"), theme::error()),
        State::Refused => (t!("compile.workers.state_refused"), theme::error()),
        State::Starting => (t!("compile.workers.state_starting"), theme::warning()),
        State::Disabled => (t!("compile.workers.state_disabled"), theme::text_weak()),
        State::Unknown => (t!("compile.workers.state_unknown"), theme::text_weak()),
    }
}

fn path_edit(ui: &mut Ui, label: &str, tip: &str, value: &mut Option<PathBuf>) -> bool {
    let mut text = value.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.label(label).on_hover_text(tip);
        if ui.add(egui::TextEdit::singleline(&mut text).desired_width(200.0)).changed() {
            *value = (!text.trim().is_empty()).then(|| PathBuf::from(text.trim()));
            changed = true;
        }
    });
    changed
}

fn check_all(w: &WorkerSettings, ctx: &egui::Context) {
    if BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let addrs: Vec<String> = w.lan.iter().filter(|x| x.enabled && !x.address.trim().is_empty()).map(|x| x.address.clone()).collect();
    let pw = super::workers::password(w);
    let ctx = ctx.clone();
    let _ = std::thread::Builder::new().name("hp-workers-check".into()).spawn(move || {
        if let Ok(pw) = pw {
            status::probe_all(&addrs, &pw);
        }
        BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
        ctx.request_repaint();
    });
}

/// The Workers section (under Parallel jobs).
pub(crate) fn workers_section(ui: &mut Ui, s: &mut CompileSettings) {
    egui::CollapsingHeader::new(t!("compile.workers.title")).id_salt("hp_compile_workers").show(ui, |ui| {
        ui.label(RichText::new(t!("compile.workers.tip")).weak());
        let w = &mut s.workers;
        ui.checkbox(&mut w.use_this_pc, t!("compile.workers.this_pc")).on_hover_text(t!("compile.workers.this_pc_tip"));
        ui.checkbox(&mut w.lan_enabled, t!("compile.workers.lan")).on_hover_text(t!("compile.workers.lan_tip"));
        ui.add_enabled_ui(w.lan_enabled, |ui| lan_ui(ui, w));
        ui.separator();
        ui.checkbox(&mut w.cloud.enabled, t!("compile.workers.cloud")).on_hover_text(t!("compile.workers.cloud_tip"));
        ui.add_enabled_ui(w.cloud.enabled, |ui| {
            let c = &mut w.cloud;
            path_edit(ui, t!("compile.workers.api_key_file"), t!("compile.workers.api_key_file_tip"), &mut c.api_key_file);
            path_edit(ui, t!("compile.workers.ssh_key_file"), t!("compile.workers.ssh_key_file_tip"), &mut c.ssh_key_file);
            ui.horizontal_wrapped(|ui| {
                ui.label(t!("compile.workers.cap"));
                ui.add(egui::DragValue::new(&mut c.cap_usd).range(0.1..=hp_workers::vast::HARD_MAX_CAP_USD).speed(0.1).prefix("$"));
                ui.label(t!("compile.workers.max_machines"));
                ui.add(egui::DragValue::new(&mut c.max_machines).range(1..=hp_workers::vast::HARD_MAX_MACHINES));
                ui.label(t!("compile.workers.max_dph"));
                ui.add(egui::DragValue::new(&mut c.max_dph).range(0.05..=5.0).speed(0.01).prefix("$"));
            });
            ui.label(RichText::new(t!("compile.workers.cloud_confirm_note")).weak());
        });
    });
}

fn lan_ui(ui: &mut Ui, w: &mut WorkerSettings) {
    let table = status::snapshot();
    let mut remove = None;
    egui::Grid::new("hp_compile_workers_lan").num_columns(4).spacing([8.0, 4.0]).show(ui, |ui| {
        for (i, x) in w.lan.iter_mut().enumerate() {
            ui.checkbox(&mut x.enabled, "");
            ui.add(egui::TextEdit::singleline(&mut x.address).desired_width(140.0).hint_text(t!("compile.workers.address_hint")));
            let addr = hp_workers::with_default_port(&x.address);
            match table.iter().find(|s| s.address == addr) {
                Some(st) => {
                    let (text, color) = state_text(st.state);
                    let detail = match (&st.info, &st.current) {
                        (_, Some(map)) => tf!("compile.workers.compiling", map),
                        (Some(info), None) => tf!("compile.workers.info", info.name, info.cores, info.slots),
                        _ => st.last_error.clone().unwrap_or_default(),
                    };
                    ui.label(RichText::new(text).color(color)).on_hover_text(detail);
                    if x.name.is_empty()
                        && let Some(info) = &st.info
                    {
                        x.name.clone_from(&info.name);
                    }
                }
                None => {
                    ui.label(RichText::new(t!("compile.workers.state_unknown")).weak());
                }
            }
            if ui.small_button("✖").on_hover_text(t!("common.remove")).clicked() {
                remove = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some(i) = remove {
        status::remove(&hp_workers::with_default_port(&w.lan[i].address));
        w.lan.remove(i);
    }
    let id = ui.scope_id().with("hp_workers_new_address");
    let mut new_addr: String = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::TextEdit::singleline(&mut new_addr).desired_width(140.0).hint_text(t!("compile.workers.address_hint")));
        if ui.add_enabled(!new_addr.trim().is_empty(), egui::Button::new(t!("compile.workers.add"))).clicked() {
            add_worker(w, &new_addr, "");
            new_addr.clear();
        }
        let busy = BUSY.load(std::sync::atomic::Ordering::Relaxed);
        if ui.add_enabled(!busy, egui::Button::new(t!("compile.workers.check"))).clicked() {
            check_all(w, ui.ctx());
        }
        if ui.add_enabled(!busy, egui::Button::new(t!("compile.workers.find"))).on_hover_text(t!("compile.workers.find_tip")).clicked() {
            let ctx = ui.ctx().clone();
            BUSY.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = std::thread::Builder::new().name("hp-workers-find".into()).spawn(move || {
                let r = hp_workers::discovery::discover(std::time::Duration::from_secs(2)).unwrap_or_default();
                *FOUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(r);
                BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
                ctx.request_repaint();
            });
        }
        if busy {
            ui.spinner();
        }
    });
    ui.data_mut(|d| d.insert_temp(id, new_addr));
    let found = FOUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    if let Some(found) = found {
        for f in found {
            add_worker(w, &f.address, &f.name);
        }
    }
    path_edit(ui, t!("compile.workers.password"), t!("compile.workers.password_tip"), &mut w.password_file);
    ui.label(RichText::new(tf!("compile.workers.password_where", w.password_path().display())).weak());
}

/// Adds a LAN worker unless its address is there already. True when added.
pub fn add_worker(w: &mut WorkerSettings, address: &str, name: &str) -> bool {
    let full = hp_workers::with_default_port(address);
    if address.trim().is_empty() || w.lan.iter().any(|x| hp_workers::with_default_port(&x.address) == full) {
        return false;
    }
    w.lan.push(LanWorker { address: address.trim().to_owned(), name: name.to_owned(), enabled: true });
    w.lan_enabled = true;
    true
}

/// Removes a LAN worker. True when it was there.
pub fn remove_worker(w: &mut WorkerSettings, address: &str) -> bool {
    let full = hp_workers::with_default_port(address);
    let before = w.lan.len();
    w.lan.retain(|x| hp_workers::with_default_port(&x.address) != full);
    status::remove(&full);
    w.lan.len() != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workers_are_added_once_and_removed() {
        let mut w = WorkerSettings::default();
        assert!(add_worker(&mut w, "10.0.0.2", "a"));
        assert!(w.lan_enabled);
        assert!(!add_worker(&mut w, "10.0.0.2:27960", "b"), "same address with the default port");
        assert!(add_worker(&mut w, "10.0.0.2:9000", ""));
        assert!(remove_worker(&mut w, "10.0.0.2:27960"));
        assert_eq!(w.lan.len(), 1);
        assert!(!remove_worker(&mut w, "nope"));
    }
}
