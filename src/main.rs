mod contact_card;
mod contact_store;
mod pear_crypto;
mod pear_host;
mod pear_identity;
mod pear_ipc;
mod pear_protocol;
mod peer;
mod peer_chat;
mod qr;

use adw::prelude::*;
use gtk::glib;
use pear_host::BareKitHost;
use pear_identity::PearTransportIdentity;
use pear_protocol::{EncryptedMessage, TrustedPeer, WorkerCommand};
use ring::rand::SecureRandom;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tomchat_noise::identity::NoiseIdentity;
use zeroize::Zeroize;

fn main() {
    let app = adw::Application::builder()
        .application_id("uk.co.tomserver.TomChat")
        .build();
    app.connect_activate(build_contacts);
    app.run();
}

fn build_contacts(app: &adw::Application) {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("TomChat")
        .default_width(1080)
        .default_height(760)
        .build();

    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
    let css = gtk::CssProvider::new();
    css.load_from_data(
        "window { background: #0a0a12; color: #e8e8f0; } \
         headerbar { background: #14141f; border-bottom: 1px solid #30243d; } \
         .title-1 { color: #ff2d96; font-weight: 800; } \
         .heading { color: #00f0ff; font-weight: 700; } \
         button { border-radius: 12px; padding: 8px 14px; } \
         button.suggested-action { background: #ff2d96; color: #ffffff; } \
         entry, textview, combobox, scrolledwindow { background: #14141f; color: #e8e8f0; border-color: #39304a; border-radius: 10px; } \
         checkbutton { color: #c9c9d8; } \
         separator { background: #30243d; } \
         .flat { color: #c9c9d8; text-align: left; } \
         .flat:hover { background: #1d1d2b; color: #00f0ff; } \
         .dim-label { color: #8a8aa0; font-size: 10px; letter-spacing: 2px; }"
    );
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
    let header = adw::HeaderBar::new();
    let status = gtk::Label::new(Some("Loading local identity and trusted contacts…"));
    status.set_wrap(true);
    status.set_xalign(0.0);

    let signing_identity = Rc::new(RefCell::new(
        contact_card::SigningIdentity::load_from_secret_service().ok(),
    ));
    let noise_identity = Rc::new(RefCell::new(NoiseIdentity::load_from_secret_service().ok()));
    let pear_identity = Rc::new(RefCell::new(
        PearTransportIdentity::load_from_secret_service().ok(),
    ));
    let store = Rc::new(contact_store::TrustedContactStore);
    let (initial_contacts, store_status) = match store.load() {
        Ok(loaded) => (
            loaded,
            "Trusted contacts loaded from your desktop keyring.".to_string(),
        ),
        Err(error) => (
            Vec::new(),
            format!("Contact storage is unavailable: {error}"),
        ),
    };
    let contacts = Rc::new(RefCell::new(initial_contacts));
    let pear_worker: Rc<RefCell<Option<BareKitHost>>> = Rc::new(RefCell::new(None));
    let pear_worker_ready = Rc::new(Cell::new(false));
    let pear_worker_configured = Rc::new(Cell::new(false));
    let pear_worker_config_sent = Rc::new(Cell::new(false));
    let seen_pear_messages = Rc::new(RefCell::new(HashSet::<String>::new()));
    let last_pear_history_poll = Rc::new(RefCell::new(Instant::now()));
    let pear_history_cursor = Rc::new(RefCell::new(None::<String>));
    let pear_history_has_more = Rc::new(Cell::new(false));
    let pear_history_loading_older = Rc::new(Cell::new(false));

    let own_card = gtk::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk::WrapMode::WordChar)
        .height_request(90)
        .build();
    own_card.set_vexpand(false);
    refresh_own_card(
        &own_card,
        &signing_identity.borrow(),
        &noise_identity.borrow(),
        &pear_identity.borrow(),
    );

    let qr_actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let show_qr = gtk::Button::with_label("Show my QR code");
    show_qr.add_css_class("suggested-action");
    let scan_qr = gtk::Button::with_label("Scan QR from image");
    let webcam_qr = gtk::Button::with_label("Scan with webcam");
    qr_actions.append(&show_qr);
    qr_actions.append(&scan_qr);
    qr_actions.append(&webcam_qr);

    let create_confirm = gtk::CheckButton::with_label(
        "This is a new device. I understand creating a new identity will not recover an existing one."
    );
    let create_identity = gtk::Button::with_label("Create new device identity");
    let pear_upgrade_available = signing_identity.borrow().is_some()
        && noise_identity.borrow().is_some()
        && pear_identity.borrow().is_none();
    create_identity.set_label(if pear_upgrade_available {
        "Add Pear transport identity"
    } else {
        "Create new device identity"
    });
    create_confirm.set_label(if pear_upgrade_available {
        Some("I understand this updates my signed contact QR; contacts must scan it again.")
    } else {
        Some("This is a new device. I understand creating a new identity will not recover an existing one.")
    });
    create_identity.set_sensitive(false);
    let create_for_toggle = create_identity.clone();
    create_confirm.connect_toggled(move |check| create_for_toggle.set_sensitive(check.is_active()));

    let import_input = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .height_request(90)
        .build();
    import_input.set_vexpand(false);
    let import_scroll = gtk::ScrolledWindow::builder()
        .child(&import_input)
        .min_content_height(90)
        .build();
    let fingerprint_confirm = gtk::CheckButton::with_label(
        "I have independently checked this contact fingerprint with the person.",
    );
    let import_contact = gtk::Button::with_label("Verify and trust contact");
    import_contact.set_sensitive(false);
    let import_for_toggle = import_contact.clone();
    fingerprint_confirm
        .connect_toggled(move |check| import_for_toggle.set_sensitive(check.is_active()));

    let contact_picker = gtk::ComboBoxText::new();
    populate_contact_picker(&contact_picker, &contacts.borrow());
    let remove_contact = gtk::Button::with_label("Remove selected contact");

    let peer_address = gtk::Entry::builder()
        .placeholder_text("Pear discovery is automatic; no peer address is required")
        .hexpand(true)
        .sensitive(false)
        .build();
    let connect = gtk::Button::with_label("Connect directly");
    connect.add_css_class("suggested-action");
    let listen = gtk::Button::with_label("Legacy direct listener (disabled)");
    connect.set_label("Legacy Noise direct connection (disabled)");
    connect.set_sensitive(false);
    listen.set_sensitive(false);

    let chat_view = gtk::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk::WrapMode::WordChar)
        .vexpand(true)
        .build();
    let chat_scroll = gtk::ScrolledWindow::builder()
        .child(&chat_view)
        .min_content_height(180)
        .vexpand(true)
        .build();
    let load_older_messages = gtk::Button::with_label("Load older messages");
    load_older_messages.set_sensitive(false);
    let message_input = gtk::Entry::builder()
        .placeholder_text("Write an encrypted message…")
        .hexpand(true)
        .build();
    let send = gtk::Button::with_label("Send");
    send.set_sensitive(false);
    let message_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    message_row.append(&message_input);
    message_row.append(&send);

    let reset_history_cursor = pear_history_cursor.clone();
    let reset_history_has_more = pear_history_has_more.clone();
    let reset_history_loading = pear_history_loading_older.clone();
    let reset_history_button = load_older_messages.clone();
    let reset_history_view = chat_view.clone();
    let reset_seen_messages = seen_pear_messages.clone();
    contact_picker.connect_changed(move |_| {
        *reset_history_cursor.borrow_mut() = None;
        reset_history_has_more.set(false);
        reset_history_loading.set(false);
        reset_history_button.set_sensitive(false);
        reset_history_view.buffer().set_text("");
        reset_seen_messages.borrow_mut().clear();
    });

    let contacts_page = gtk::Box::new(gtk::Orientation::Vertical, 14);
    contacts_page.set_margin_top(24);
    contacts_page.set_margin_bottom(24);
    contacts_page.set_margin_start(24);
    contacts_page.set_margin_end(24);
    let title = gtk::Label::new(Some("TomChat"));
    title.add_css_class("title-1");
    title.set_xalign(0.0);
    contacts_page.append(&title);
    contacts_page.append(&status);

    contacts_page.append(&heading("Your signed contact card"));
    let own_scroll = gtk::ScrolledWindow::builder()
        .child(&own_card)
        .min_content_height(90)
        .build();
    contacts_page.append(&own_scroll);
    contacts_page.append(&qr_actions);
    contacts_page.append(&create_confirm);
    contacts_page.append(&create_identity);

    contacts_page.append(&heading("Add a trusted contact"));
    let import_instructions = gtk::Label::new(Some(
        "Scan a contact QR image or paste a signed V2 contact card. The signature is verified locally and the Noise key is bound to the signing identity. Compare the fingerprint with the person before trusting them."
    ));
    import_instructions.set_wrap(true);
    import_instructions.set_xalign(0.0);
    contacts_page.append(&import_instructions);
    contacts_page.append(&import_scroll);
    contacts_page.append(&fingerprint_confirm);
    contacts_page.append(&import_contact);

    contacts_page.append(&heading("Direct connection"));
    contacts_page.append(&contact_picker);
    contacts_page.append(&remove_contact);
    contacts_page.append(&peer_address);
    let connection_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    connection_buttons.append(&connect);
    connection_buttons.append(&listen);
    contacts_page.append(&connection_buttons);

    let chat_page = gtk::Box::new(gtk::Orientation::Vertical, 14);
    chat_page.set_margin_top(24);
    chat_page.set_margin_bottom(24);
    chat_page.set_margin_start(24);
    chat_page.set_margin_end(24);
    chat_page.append(&heading("Encrypted conversation"));
    let chat_intro = gtk::Label::new(Some("Messages travel directly between authenticated peers and are encrypted with the established Noise session."));
    chat_intro.set_wrap(true);
    chat_intro.set_xalign(0.0);
    chat_page.append(&chat_intro);
    chat_page.append(&load_older_messages);
    chat_page.append(&chat_scroll);
    chat_page.append(&message_row);

    let settings_page = gtk::Box::new(gtk::Orientation::Vertical, 14);
    settings_page.set_margin_top(24);
    settings_page.set_margin_bottom(24);
    settings_page.set_margin_start(24);
    settings_page.set_margin_end(24);
    settings_page.append(&heading("Privacy and device identity"));
    let settings_copy = gtk::Label::new(Some("Your signing and Noise identities are stored in the desktop Secret Service keyring. TomChat does not silently replace an existing identity. Contact cards are signed, verified locally and require fingerprint confirmation before being trusted. Keep your device keyring backed up using your desktop's secure recovery process."));
    settings_copy.set_wrap(true);
    settings_copy.set_xalign(0.0);
    settings_page.append(&settings_copy);

    let stack = gtk::Stack::builder()
        .hexpand(true)
        .vexpand(true)
        .transition_type(gtk::StackTransitionType::Crossfade)
        .build();
    stack.add_named(&contacts_page, Some("contacts"));
    stack.add_named(&chat_page, Some("chats"));
    stack.add_named(&settings_page, Some("settings"));

    let sidebar = gtk::Box::new(gtk::Orientation::Vertical, 10);
    sidebar.set_width_request(190);
    sidebar.set_margin_top(20);
    sidebar.set_margin_bottom(20);
    sidebar.set_margin_start(14);
    sidebar.set_margin_end(14);
    let brand = gtk::Label::new(Some("TOMCHAT"));
    brand.add_css_class("title-1");
    sidebar.append(&brand);
    let nav_contacts = gtk::Button::with_label("◎   Contacts");
    let nav_chats = gtk::Button::with_label("▤   Chats");
    let nav_settings = gtk::Button::with_label("⚙   Settings");
    nav_contacts.add_css_class("flat");
    nav_chats.add_css_class("flat");
    nav_settings.add_css_class("flat");
    sidebar.append(&nav_contacts);
    sidebar.append(&nav_chats);
    sidebar.append(&nav_settings);
    let sidebar_note = gtk::Label::new(Some("DIRECT PEER CHAT"));
    sidebar_note.add_css_class("dim-label");
    sidebar_note.set_wrap(true);
    sidebar_note.set_xalign(0.0);
    sidebar.append(&sidebar_note);
    let nav_stack = stack.clone();
    nav_contacts.connect_clicked(move |_| nav_stack.set_visible_child_name("contacts"));
    let nav_stack = stack.clone();
    nav_chats.connect_clicked(move |_| nav_stack.set_visible_child_name("chats"));
    let nav_stack = stack.clone();
    nav_settings.connect_clicked(move |_| nav_stack.set_visible_child_name("settings"));

    let shell = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    shell.append(&sidebar);
    let divider = gtk::Separator::new(gtk::Orientation::Vertical);
    shell.append(&divider);
    shell.append(&stack);

    let page = adw::ToolbarView::new();
    page.add_top_bar(&header);
    page.set_content(Some(&shell));
    window.set_content(Some(&page));

    let qr_status = status.clone();
    let qr_card_view = own_card.clone();
    let qr_parent = window.clone();
    show_qr.connect_clicked(move |_| {
        let buffer = qr_card_view.buffer();
        let encoded = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).to_string();
        if !encoded.starts_with("TOMCHAT-CONTACT-V2.") {
            qr_status.set_text("Create or recover your device identity before displaying a QR code.");
            return;
        }
        match qr::write_png(encoded.trim()) {
            Ok(path) => {
                let qr_window = gtk::Window::builder()
                    .title("Your TomChat contact QR code")
                    .transient_for(&qr_parent)
                    .modal(true)
                    .default_width(440)
                    .default_height(520)
                    .build();
                let panel = gtk::Box::new(gtk::Orientation::Vertical, 12);
                panel.set_margin_top(20);
                panel.set_margin_bottom(20);
                panel.set_margin_start(20);
                panel.set_margin_end(20);
                let picture = gtk::Picture::for_filename(&path);
                picture.set_can_shrink(true);
                picture.set_size_request(360, 360);
                panel.append(&picture);
                let hint = gtk::Label::new(Some("Let another TomChat user scan this code, then compare fingerprints before trusting the contact."));
                hint.set_wrap(true);
                panel.append(&hint);
                let close = gtk::Button::with_label("Close");
                let close_window = qr_window.clone();
                close.connect_clicked(move |_| close_window.close());
                panel.append(&close);
                qr_window.set_child(Some(&panel));
                let cleanup = path.clone();
                qr_window.connect_close_request(move |_| {
                    let _ = std::fs::remove_file(&cleanup);
                    glib::Propagation::Proceed
                });
                qr_window.present();
            }
            Err(error) => qr_status.set_text(&format!("Could not generate contact QR code: {error}")),
        }
    });

    let scan_status = status.clone();
    let scan_parent = window.clone();
    let scan_input = import_input.clone();
    let scan_confirm = fingerprint_confirm.clone();
    scan_qr.connect_clicked(move |_| {
        let chooser = gtk::FileChooserNative::new(
            Some("Choose an image containing a TomChat QR code"),
            Some(&scan_parent),
            gtk::FileChooserAction::Open,
            Some("Open"),
            Some("Cancel"),
        );
        let input = scan_input.clone();
        let status = scan_status.clone();
        let confirm = scan_confirm.clone();
        chooser.connect_response(move |dialog, response| {
            if response == gtk::ResponseType::Accept {
                if let Some(path) = dialog.file().and_then(|file| file.path()) {
                    match qr::decode_image(&path) {
                        Ok(payload) => {
                            input.buffer().set_text(&payload);
                            confirm.set_active(false);
                            status.set_text("QR decoded. Compare the displayed fingerprint with the person, tick the confirmation box, then verify and trust the contact.");
                        }
                        Err(error) => status.set_text(&format!("Could not read a TomChat QR code from that image: {error}")),
                    }
                }
            }
            dialog.destroy();
        });
        chooser.show();
    });

    let webcam_status = status.clone();
    let webcam_input = import_input.clone();
    let webcam_confirm = fingerprint_confirm.clone();
    let webcam_button = webcam_qr.clone();
    webcam_qr.connect_clicked(move |_| {
        webcam_button.set_sensitive(false);
        webcam_status.set_text("Opening your webcam for a QR code…");
        let (tx, rx) = mpsc::channel::<Result<String, String>>();
        std::thread::spawn(move || {
            let _ = tx.send(qr::scan_webcam_once());
        });
        let status = webcam_status.clone();
        let input = webcam_input.clone();
        let confirm = webcam_confirm.clone();
        let button = webcam_button.clone();
        glib::timeout_add_local(Duration::from_millis(100), move || {
            match rx.try_recv() {
                Ok(Ok(payload)) => {
                    input.buffer().set_text(&payload);
                    confirm.set_active(false);
                    status.set_text("Webcam QR decoded. Compare the fingerprint with the person, then confirm before trusting the contact.");
                    button.set_sensitive(true);
                    glib::ControlFlow::Break
                }
                Ok(Err(error)) => {
                    status.set_text(&format!("Webcam QR scan failed: {error}"));
                    button.set_sensitive(true);
                    glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => {
                    status.set_text("Webcam QR scanner stopped unexpectedly.");
                    button.set_sensitive(true);
                    glib::ControlFlow::Break
                }
            }
        });
    });

    let create_status = status.clone();
    let signing_for_create = signing_identity.clone();
    let noise_for_create = noise_identity.clone();
    let pear_for_create = pear_identity.clone();
    let own_card_for_create = own_card.clone();
    let confirm_for_create = create_confirm.clone();
    let create_button_for_create = create_identity.clone();
    create_identity.connect_clicked(move |_| {
        if !confirm_for_create.is_active() {
            create_status.set_text("Confirm that this is a new device before creating an identity.");
            return;
        }
        if signing_for_create.borrow().is_some()
            && noise_for_create.borrow().is_some()
            && pear_for_create.borrow().is_none()
        {
            let pear = match PearTransportIdentity::generate() {
                Ok(identity) => identity,
                Err(error) => {
                    create_status.set_text(&format!("Could not create Pear transport identity: {error}"));
                    return;
                }
            };
            match pear.save_to_secret_service() {
                Ok(()) => {
                    *pear_for_create.borrow_mut() = Some(pear);
                    refresh_own_card(
                        &own_card_for_create,
                        &signing_for_create.borrow(),
                        &noise_for_create.borrow(),
                        &pear_for_create.borrow(),
                    );
                    create_status.set_text("Pear transport identity added. Share the updated V3 QR card with trusted contacts.");
                    confirm_for_create.set_active(false);
                }
                Err(error) => create_status.set_text(&format!("Could not securely save Pear transport identity: {error}")),
            }
            return;
        }
        if signing_for_create.borrow().is_some()
            || noise_for_create.borrow().is_some()
            || pear_for_create.borrow().is_some()
        {
            create_status.set_text("A partial or existing identity was found. Refusing to replace keys; recover the missing identity instead.");
            return;
        }
        create_button_for_create.set_sensitive(false);
        let signing = match contact_card::SigningIdentity::generate() {
            Ok(identity) => identity,
            Err(error) => {
                create_status.set_text(&format!("Could not create signing identity: {error}"));
                return;
            }
        };
        let noise = match NoiseIdentity::generate() {
            Ok(identity) => identity,
            Err(error) => {
                create_status.set_text(&format!("Could not create Noise identity: {error}"));
                return;
            }
        };
        let pear = match PearTransportIdentity::generate() {
            Ok(identity) => identity,
            Err(error) => {
                create_status.set_text(&format!("Could not create Pear transport identity: {error}"));
                return;
            }
        };
        match signing.save_to_secret_service() {
            Ok(()) => {}
            Err(error) => {
                create_status.set_text(&format!("Could not securely save signing identity: {error}"));
                return;
            }
        }
        match noise.save_to_secret_service() {
            Ok(()) => match pear.save_to_secret_service() {
                Ok(()) => {
                    *signing_for_create.borrow_mut() = Some(signing);
                    *noise_for_create.borrow_mut() = Some(noise);
                    *pear_for_create.borrow_mut() = Some(pear);
                    refresh_own_card(
                        &own_card_for_create,
                        &signing_for_create.borrow(),
                        &noise_for_create.borrow(),
                        &pear_for_create.borrow(),
                    );
                    create_status.set_text("New P-256, Noise and Pear identities created and saved in your desktop keyring.");
                    confirm_for_create.set_active(false);
                }
                Err(error) => {
                    create_status.set_text(&format!("The signing and Noise keys were saved, but the Pear key could not be saved: {error}. Identity setup is incomplete; do not create another identity."));
                }
            },
            Err(error) => {
                create_status.set_text(&format!("The signing key was saved, but the Noise key could not be saved: {error}. Identity setup is incomplete; do not create another identity."));
            }
        }
    });

    let import_store = store.clone();
    let import_contacts = contacts.clone();
    let picker_for_import = contact_picker.clone();
    let input_for_import = import_input.clone();
    let status_for_import = status.clone();
    let confirm_for_import = fingerprint_confirm.clone();
    let pear_for_import = pear_identity.clone();
    let worker_for_import = pear_worker.clone();
    let worker_config_sent_for_import = pear_worker_config_sent.clone();
    import_contact.connect_clicked(move |_| {
        if !confirm_for_import.is_active() {
            status_for_import.set_text("Check the contact fingerprint with the person before trusting this identity.");
            return;
        }
        let buffer = input_for_import.buffer();
        let start = buffer.start_iter();
        let end = buffer.end_iter();
        let encoded = buffer.text(&start, &end, false).to_string();
        if encoded.trim().is_empty() {
            status_for_import.set_text("Paste a signed contact card first.");
            return;
        }
        // A V3 Pear key must be usable with this device's own transport identity
        // before it is accepted into the trusted-contact store.
        let parsed_card = match contact_card::ContactCard::decode(encoded.trim()) {
            Ok(card) => card,
            Err(error) => {
                status_for_import.set_text(&format!("Contact card is invalid: {error}"));
                return;
            }
        };
        if let Some(remote_key) = parsed_card.pear_transport_public_key.as_ref() {
            let local = pear_for_import.borrow();
            let Some(local) = local.as_ref() else {
                status_for_import.set_text("Create or recover this device's Pear identity before trusting a Pear contact.");
                return;
            };
            if let Err(error) = local.derive(remote_key) {
                status_for_import.set_text(&format!("Pear transport key validation failed: {error}"));
                return;
            }
        }
        match import_store.import(encoded.trim()) {
            Ok(updated) => {
                *import_contacts.borrow_mut() = updated;
                populate_contact_picker(&picker_for_import, &import_contacts.borrow());
                if worker_config_sent_for_import.get()
                    && parsed_card.pear_transport_public_key.is_some()
                {
                    if let (Some(worker), Some(local)) = (
                        worker_for_import.borrow_mut().as_mut(),
                        pear_for_import.borrow().as_ref(),
                    ) {
                        if let Err(error) = trust_pear_contact(worker, local, &parsed_card) {
                            status_for_import.set_text(&format!("Contact saved, but Pear worker trust update failed: {error}"));
                            return;
                        }
                    }
                }
                buffer.set_text("");
                confirm_for_import.set_active(false);
                status_for_import.set_text("Contact signature verified and saved. Pear messaging requires a V3 card with a signed Pear transport key.");
            }
            Err(error) => status_for_import.set_text(&format!("Contact was not imported: {error}")),
        }
    });

    let remove_store = store.clone();
    let remove_contacts = contacts.clone();
    let remove_picker = contact_picker.clone();
    let remove_status = status.clone();
    let worker_for_remove = pear_worker.clone();
    let worker_config_sent_for_remove = pear_worker_config_sent.clone();
    remove_contact.connect_clicked(move |_| {
        let Some(contact) = selected_contact(&remove_picker, &remove_contacts.borrow()) else {
            remove_status.set_text("Select a trusted Pear contact to remove.");
            return;
        };
        let removed_transport_key = contact
            .pear_transport_public_key
            .map(|key| hex_encode_bytes(&key));
        match remove_store.remove(&contact.fingerprint) {
            Ok(updated) => {
                *remove_contacts.borrow_mut() = updated;
                if worker_config_sent_for_remove.get() {
                    if let (Some(worker), Some(transport_key)) = (
                        worker_for_remove.borrow_mut().as_mut(),
                        removed_transport_key,
                    ) {
                        if let Err(error) =
                            worker.send(&WorkerCommand::UntrustPeer { transport_key })
                        {
                            remove_status.set_text(&format!(
                                "Contact removed locally, but Pear worker update failed: {error}"
                            ));
                            return;
                        }
                    }
                }
                populate_contact_picker(&remove_picker, &remove_contacts.borrow());
                remove_status.set_text("Trusted contact removed from this device.");
            }
            Err(error) => remove_status.set_text(&format!("Could not remove contact: {error}")),
        }
    });

    let (connection_tx, connection_rx) = mpsc::channel::<Result<peer_chat::PeerChat, String>>();
    let active_chat: Rc<RefCell<Option<peer_chat::PeerChat>>> = Rc::new(RefCell::new(None));

    let connect_status = status.clone();
    let connect_contacts = contacts.clone();
    let connect_picker = contact_picker.clone();
    let connect_address = peer_address.clone();
    let connect_noise = noise_identity.clone();
    let connect_tx = connection_tx.clone();
    let connect_button = connect.clone();
    let listen_button = listen.clone();
    connect.connect_clicked(move |_| {
        let Some(contact) = selected_contact(&connect_picker, &connect_contacts.borrow()) else {
            connect_status.set_text("Select a trusted V2 contact first.");
            return;
        };
        let local_identity = connect_noise.borrow();
        let Some(local) = local_identity.as_ref() else {
            connect_status.set_text("Create or recover this device's Noise identity first.");
            return;
        };
        let address = connect_address.text().to_string();
        if address.trim().is_empty() {
            connect_status.set_text("Enter the peer's IP address and port.");
            return;
        }
        let mut private_key = [0u8; 32];
        local.with_private_key(|key| private_key.copy_from_slice(key));
        connect_button.set_sensitive(false);
        listen_button.set_sensitive(false);
        connect_status.set_text("Connecting directly and authenticating the signed peer identity…");
        let tx = connect_tx.clone();
        std::thread::spawn(move || {
            let result = peer::connect_peer_with_key(&address, &private_key, &contact)
                .and_then(peer_chat::PeerChat::start);
            private_key.zeroize();
            let _ = tx.send(result);
        });
    });

    let listen_status = status.clone();
    let listen_contacts = contacts.clone();
    let listen_picker = contact_picker.clone();
    let listen_noise = noise_identity.clone();
    let listen_tx = connection_tx.clone();
    let connect_button_for_listen = connect.clone();
    let listen_button_for_listen = listen.clone();
    listen.connect_clicked(move |_| {
        let Some(contact) = selected_contact(&listen_picker, &listen_contacts.borrow()) else {
            listen_status.set_text("Select a trusted V2 contact first.");
            return;
        };
        let local_identity = listen_noise.borrow();
        let Some(local) = local_identity.as_ref() else {
            listen_status.set_text("Create or recover this device's Noise identity first.");
            return;
        };
        let mut private_key = [0u8; 32];
        local.with_private_key(|key| private_key.copy_from_slice(key));
        connect_button_for_listen.set_sensitive(false);
        listen_button_for_listen.set_sensitive(false);
        listen_status.set_text("Waiting for the selected contact on TCP port 46321. Allow incoming connections in your firewall.");
        let tx = listen_tx.clone();
        std::thread::spawn(move || {
            let result = peer::accept_peer_with_key("0.0.0.0:46321", &private_key, &contact)
                .and_then(peer_chat::PeerChat::start);
            private_key.zeroize();
            let _ = tx.send(result);
        });
    });

    let poll_chat = active_chat.clone();
    let poll_status = status.clone();
    let poll_connect = connect.clone();
    let poll_listen = listen.clone();
    let poll_send = send.clone();
    let poll_view = chat_view.clone();
    glib::timeout_add_local(Duration::from_millis(100), move || {
        match connection_rx.try_recv() {
            Ok(Ok(chat)) => {
                *poll_chat.borrow_mut() = Some(chat);
                poll_status.set_text("Direct peer authenticated. Messages are encrypted with the established Noise session.");
                poll_connect.set_sensitive(true);
                poll_listen.set_sensitive(true);
                poll_send.set_sensitive(true);
                append_chat_line(
                    &poll_view,
                    "System",
                    "Encrypted direct connection established.",
                );
            }
            Ok(Err(error)) => {
                poll_status.set_text(&error);
                poll_connect.set_sensitive(true);
                poll_listen.set_sensitive(true);
                poll_send.set_sensitive(false);
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => return glib::ControlFlow::Break,
        }

        let mut disconnected = false;
        if let Some(chat) = poll_chat.borrow().as_ref() {
            while let Some(message) = chat.try_receive() {
                match message {
                    Ok(text) => append_chat_line(&poll_view, "Peer", &text),
                    Err(error) => {
                        poll_status.set_text(&error);
                        poll_send.set_sensitive(false);
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if disconnected {
            *poll_chat.borrow_mut() = None;
        }
        glib::ControlFlow::Continue
    });

    let older_worker = pear_worker.clone();
    let older_configured = pear_worker_configured.clone();
    let older_cursor = pear_history_cursor.clone();
    let older_loading = pear_history_loading_older.clone();
    let older_button = load_older_messages.clone();
    let older_contacts = contacts.clone();
    let older_picker = contact_picker.clone();
    let older_status = status.clone();
    load_older_messages.connect_clicked(move |_| {
        if older_loading.get() || !older_configured.get() {
            return;
        }
        let Some(cursor) = older_cursor.borrow().clone() else {
            older_status.set_text("There are no older Pear messages to load yet.");
            return;
        };
        let Some(contact) = selected_contact(&older_picker, &older_contacts.borrow()) else {
            older_status.set_text("Select a trusted Pear contact before loading history.");
            return;
        };
        let Some(remote_key) = contact.pear_transport_public_key else {
            return;
        };
        let request_id = match new_message_id() {
            Ok(id) => id,
            Err(error) => {
                older_status.set_text(&error);
                return;
            }
        };
        let result = older_worker
            .borrow_mut()
            .as_mut()
            .ok_or_else(|| "Pear worker is unavailable.".to_string())
            .and_then(|host| {
                host.send(&WorkerCommand::ListMessages {
                    transport_key: hex_encode_bytes(&remote_key),
                    request_id,
                    cursor: Some(cursor),
                })
            });
        match result {
            Ok(()) => {
                older_loading.set(true);
                older_button.set_sensitive(false);
                older_status.set_text("Loading older encrypted messages from your peer feeds…");
            }
            Err(error) => {
                older_status.set_text(&format!("Could not request older Pear history: {error}"))
            }
        }
    });

    let send_worker = pear_worker.clone();
    let send_configured = pear_worker_configured.clone();
    let send_identity = pear_identity.clone();
    let send_signing = signing_identity.clone();
    let send_contacts = contacts.clone();
    let send_picker = contact_picker.clone();
    let send_view = chat_view.clone();
    let send_input = message_input.clone();
    let send_status = status.clone();
    let send_seen_messages = seen_pear_messages.clone();
    let send_input_for_clear = send_input.clone();
    let send_message_action = Rc::new(move |message: String| {
        if !send_configured.get() {
            send_status.set_text(
                "Pear messaging is not ready. Create or load this device's Pear identity first.",
            );
            return;
        }
        let Some(contact) = selected_contact(&send_picker, &send_contacts.borrow()) else {
            send_status.set_text("Select a verified V3 Pear contact before sending.");
            return;
        };
        let identity_guard = send_identity.borrow();
        let Some(identity) = identity_guard.as_ref() else {
            send_status.set_text("This device's Pear identity is unavailable.");
            return;
        };
        let signing_guard = send_signing.borrow();
        let Some(signing) = signing_guard.as_ref() else {
            send_status.set_text("This device's signing identity is unavailable.");
            return;
        };
        let mut worker = send_worker.borrow_mut();
        let Some(host) = worker.as_mut() else {
            send_status.set_text("Pear worker is unavailable.");
            return;
        };
        match send_pear_message(host, identity, signing, &contact, &message) {
            Ok(message_id) => {
                send_seen_messages.borrow_mut().insert(message_id);
                append_chat_line(&send_view, "You", &message);
                send_input_for_clear.set_text("");
                send_status.set_text("Encrypted message queued for the Pear worker; waiting for local commit and peer replication.");
            }
            Err(error) => send_status.set_text(&format!("Could not send Pear message: {error}")),
        }
    });
    let send_action_button = send_message_action.clone();
    send.connect_clicked(move |_| {
        let message = send_input.text().to_string();
        send_action_button(message);
    });
    let send_action_enter = send_message_action.clone();
    message_input.connect_activate(move |entry| {
        send_action_enter(entry.text().to_string());
    });

    if signing_identity.borrow().is_some()
        && noise_identity.borrow().is_some()
        && pear_identity.borrow().is_some()
    {
        status.set_text(&store_status);
    } else if signing_identity.borrow().is_some()
        || noise_identity.borrow().is_some()
        || pear_identity.borrow().is_some()
    {
        status.set_text("Only part of this device identity could be loaded. TomChat will not replace keys; recover the missing key before connecting.");
    } else {
        status.set_text(&format!(
            "{store_status} Create a new identity only if this is a new device."
        ));
    }

    // Start the shared Pear worker and provision it only after the worker reports
    // readiness. Identity and trusted-peer keys remain owned by the native host.
    match BareKitHost::start_from_environment() {
        Ok(host) => {
            *pear_worker.borrow_mut() = Some(host);
            let worker_status = status.clone();
            let worker = pear_worker.clone();
            let ready = pear_worker_ready.clone();
            let configured = pear_worker_configured.clone();
            let config_sent = pear_worker_config_sent.clone();
            let identity = pear_identity.clone();
            let local_signing = signing_identity.clone();
            let trusted_contacts = contacts.clone();
            let picker = contact_picker.clone();
            let history_view = chat_view.clone();
            let seen_messages = seen_pear_messages.clone();
            let last_history_poll = last_pear_history_poll.clone();
            let history_cursor = pear_history_cursor.clone();
            let history_has_more = pear_history_has_more.clone();
            let history_loading = pear_history_loading_older.clone();
            let older_button = load_older_messages.clone();
            let send_button = send.clone();
            glib::timeout_add_local(Duration::from_millis(100), move || {
                let mut host_ref = worker.borrow_mut();
                let Some(host) = host_ref.as_mut() else {
                    return glib::ControlFlow::Continue;
                };
                match host.poll_events() {
                    Ok(events) => {
                        for event in events {
                            match event {
                                pear_protocol::WorkerEvent::BackendReady { .. } => {
                                    ready.set(true);
                                    worker_status.set_text("Pear/Bare worker ready; waiting for a local Pear identity.");
                                }
                                pear_protocol::WorkerEvent::IdentityConfigured {
                                    trusted_peer_count,
                                } => {
                                    configured.set(true);
                                    send_button.set_sensitive(true);
                                    worker_status.set_text(&format!("Pear identity configured; {trusted_peer_count} trusted contacts provisioned."));
                                }
                                pear_protocol::WorkerEvent::MessageStored { .. } => {
                                    worker_status.set_text(
                                        "Encrypted message stored in the local Pear feed.",
                                    );
                                }
                                pear_protocol::WorkerEvent::MessageListResult {
                                    transport_key,
                                    cursor,
                                    next_cursor,
                                    messages,
                                    has_more,
                                    ..
                                } => {
                                    let contact =
                                        selected_contact(&picker, &trusted_contacts.borrow());
                                    let Some(contact) = contact.filter(|contact| {
                                        contact
                                            .pear_transport_public_key
                                            .map(|key| hex_encode_bytes(&key) == transport_key)
                                            .unwrap_or(false)
                                    }) else {
                                        continue;
                                    };
                                    let older_page = cursor.is_some();
                                    if older_page {
                                        history_loading.set(false);
                                    }
                                    if older_page || history_cursor.borrow().is_none() {
                                        if next_cursor.is_some() {
                                            *history_cursor.borrow_mut() = next_cursor;
                                        }
                                        history_has_more.set(has_more);
                                        older_button
                                            .set_sensitive(has_more && !history_loading.get());
                                    }
                                    let Some(remote_key) = contact.pear_transport_public_key else {
                                        continue;
                                    };
                                    let identity_guard = identity.borrow();
                                    let Some(local_identity) = identity_guard.as_ref() else {
                                        continue;
                                    };
                                    let material = match local_identity.derive(&remote_key) {
                                        Ok(material) => material,
                                        Err(error) => {
                                            worker_status.set_text(&format!(
                                                "Could not derive Pear history key: {error}"
                                            ));
                                            continue;
                                        }
                                    };
                                    let signing_guard = local_signing.borrow();
                                    let local_fingerprint = signing_guard
                                        .as_ref()
                                        .map(|signing| signing.fingerprint())
                                        .unwrap_or_default();
                                    let local_transport =
                                        hex_encode_bytes(local_identity.public_key());
                                    let mut decoded_messages = Vec::new();
                                    for message in messages {
                                        if !seen_messages.borrow_mut().insert(message.id.clone()) {
                                            continue;
                                        }
                                        let expected_fingerprint =
                                            if message.writer_transport_key == local_transport {
                                                if local_fingerprint.is_empty() {
                                                    continue;
                                                }
                                                local_fingerprint.as_str()
                                            } else {
                                                contact.fingerprint.as_str()
                                            };
                                        if message.sender_fingerprint != expected_fingerprint {
                                            worker_status.set_text("A replicated message did not match the trusted sender fingerprint; it was not displayed.");
                                            continue;
                                        }
                                        match pear_crypto::decrypt(
                                            &material.conversation_key,
                                            &message.ciphertext,
                                            &message.id,
                                            &message.sender_fingerprint,
                                            message.created_at,
                                        ) {
                                            Ok(plaintext) => {
                                                let sender = if message.writer_transport_key == local_transport {
                                                    "You".to_string()
                                                } else {
                                                    contact.display_name.clone()
                                                };
                                                decoded_messages.push((sender, plaintext));
                                            }
                                            Err(error) => worker_status.set_text(&format!("Could not decrypt replicated Pear message: {error}")),
                                        }
                                    }
                                    if older_page {
                                        for (sender, plaintext) in
                                            decoded_messages.into_iter().rev()
                                        {
                                            prepend_chat_line(&history_view, &sender, &plaintext);
                                        }
                                    } else {
                                        for (sender, plaintext) in decoded_messages {
                                            append_chat_line(&history_view, &sender, &plaintext);
                                        }
                                    }
                                }
                                pear_protocol::WorkerEvent::BackendError { message }
                                | pear_protocol::WorkerEvent::BackendFatal { message } => {
                                    history_loading.set(false);
                                    older_button.set_sensitive(history_has_more.get());
                                    worker_status
                                        .set_text(&format!("Pear worker error: {message}"));
                                }
                                other => worker_status.set_text(&format!("Pear worker: {other:?}")),
                            }
                        }
                    }
                    Err(error) => {
                        worker_status.set_text(&format!("Pear worker IPC error: {error}"));
                        return glib::ControlFlow::Break;
                    }
                }
                if ready.get() && !config_sent.get() {
                    let identity_guard = identity.borrow();
                    if let Some(identity) = identity_guard.as_ref() {
                        match configure_pear_worker(host, identity, &trusted_contacts.borrow()) {
                            Ok(()) => {
                                config_sent.set(true);
                                worker_status.set_text("Pear identity and verified contacts sent to the worker; waiting for confirmation…");
                            }
                            Err(error) => worker_status
                                .set_text(&format!("Could not configure Pear worker: {error}")),
                        }
                    }
                }
                if configured.get()
                    && last_history_poll.borrow().elapsed() >= Duration::from_secs(1)
                {
                    *last_history_poll.borrow_mut() = Instant::now();
                    if let Some(contact) = selected_contact(&picker, &trusted_contacts.borrow()) {
                        if let Some(remote_key) = contact.pear_transport_public_key {
                            match new_message_id() {
                                Ok(request_id) => {
                                    let command = WorkerCommand::ListMessages {
                                        transport_key: hex_encode_bytes(&remote_key),
                                        request_id,
                                        cursor: None,
                                    };
                                    if let Err(error) = host.send(&command) {
                                        worker_status.set_text(&format!(
                                            "Could not refresh Pear message history: {error}"
                                        ));
                                    }
                                }
                                Err(error) => worker_status.set_text(&error),
                            }
                        }
                    }
                }
                glib::ControlFlow::Continue
            });
        }
        Err(error) => status.set_text(&format!(
            "Pear worker unavailable: {error}. The native contact UI remains available."
        )),
    }

    window.present();
}

fn send_pear_message(
    host: &mut BareKitHost,
    identity: &PearTransportIdentity,
    signing: &contact_card::SigningIdentity,
    contact: &contact_card::ContactCard,
    plaintext: &str,
) -> Result<String, String> {
    let remote_key = contact
        .pear_transport_public_key
        .ok_or_else(|| "Selected contact has no signed Pear transport key.".to_string())?;
    let material = identity
        .derive(&remote_key)
        .map_err(|error| format!("Could not derive Pear conversation key: {error}"))?;
    let id = new_message_id()?;
    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "System clock is before the Unix epoch.".to_string())?
        .as_millis() as u64;
    let sender_fingerprint = signing.fingerprint();
    let ciphertext = pear_crypto::encrypt(
        &material.conversation_key,
        plaintext,
        &id,
        &sender_fingerprint,
        created_at,
    )?;
    let command = WorkerCommand::AppendMessage {
        transport_key: hex_encode_bytes(&remote_key),
        message: EncryptedMessage {
            id: id.clone(),
            ciphertext,
            sender_fingerprint,
            created_at,
        },
    };
    host.send(&command)?;
    Ok(id)
}

fn new_message_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    ring::rand::SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "Secure random generator unavailable.".to_string())?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let raw = hex_encode_bytes(&bytes);
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &raw[0..8],
        &raw[8..12],
        &raw[12..16],
        &raw[16..20],
        &raw[20..32]
    ))
}

fn configure_pear_worker(
    host: &mut BareKitHost,
    identity: &PearTransportIdentity,
    contacts: &[contact_card::ContactCard],
) -> Result<(), String> {
    let mut trusted_peers = Vec::new();
    let mut topics = Vec::new();
    for contact in contacts {
        let Some(remote_key) = contact.pear_transport_public_key else {
            continue;
        };
        let material = identity.derive(&remote_key).map_err(|error| {
            format!(
                "Could not derive Pear conversation key for {}: {error}",
                contact.display_name
            )
        })?;
        trusted_peers.push(TrustedPeer {
            transport_key: hex_encode_bytes(&remote_key),
            conversation_key: hex_encode_bytes(&material.conversation_key),
        });
        topics.push(hex_encode_bytes(material.discovery_topic()));
    }
    let mut secret_key = identity.with_secret_key(|bytes| hex_encode_bytes(bytes));
    let mut command = WorkerCommand::ConfigureIdentity {
        public_key: hex_encode_bytes(identity.public_key()),
        secret_key: std::mem::take(&mut secret_key),
        trusted_peers,
    };
    let send_result = host.send(&command);
    secret_key.zeroize();
    if let WorkerCommand::ConfigureIdentity {
        secret_key,
        trusted_peers,
        ..
    } = &mut command
    {
        secret_key.zeroize();
        for peer in trusted_peers {
            peer.conversation_key.zeroize();
        }
    }
    send_result?;
    for topic in topics {
        host.send(&WorkerCommand::JoinSwarm { topic })?;
    }
    Ok(())
}

fn trust_pear_contact(
    host: &mut BareKitHost,
    identity: &PearTransportIdentity,
    contact: &contact_card::ContactCard,
) -> Result<(), String> {
    let remote_key = contact
        .pear_transport_public_key
        .ok_or_else(|| "This contact has no signed Pear transport key.".to_string())?;
    let material = identity
        .derive(&remote_key)
        .map_err(|error| format!("Could not derive trusted conversation key: {error}"))?;
    let peer = TrustedPeer {
        transport_key: hex_encode_bytes(&remote_key),
        conversation_key: hex_encode_bytes(&material.conversation_key),
    };
    let mut command = WorkerCommand::TrustPeer(peer);
    let result = host.send(&command);
    if let WorkerCommand::TrustPeer(peer) = &mut command {
        peer.conversation_key.zeroize();
    }
    result?;
    host.send(&WorkerCommand::JoinSwarm {
        topic: hex_encode_bytes(material.discovery_topic()),
    })
}

fn hex_encode_bytes(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(DIGITS[(byte >> 4) as usize] as char);
        output.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    output
}

fn heading(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("heading");
    label.set_xalign(0.0);
    label
}

fn refresh_own_card(
    view: &gtk::TextView,
    signing: &Option<contact_card::SigningIdentity>,
    noise: &Option<NoiseIdentity>,
    pear: &Option<PearTransportIdentity>,
) {
    let buffer = view.buffer();
    match (signing.as_ref(), noise.as_ref(), pear.as_ref()) {
        (Some(signing), Some(noise), Some(pear)) => {
            match contact_card::ContactCard::create_pear(
                "TomChat desktop",
                signing,
                *noise.public_key(),
                *pear.public_key(),
            )
            .and_then(|card| card.encode())
            {
                Ok(encoded) => buffer.set_text(&encoded),
                Err(error) => buffer.set_text(&format!("Could not create contact card: {error}")),
            }
        }
        _ => buffer.set_text(
            "Create or recover your device identity to generate a signed V3 Pear contact card.",
        ),
    }
}

fn contact_label(contact: &contact_card::ContactCard) -> String {
    format!("{} · {}", contact.display_name, &contact.fingerprint[..8])
}

fn populate_contact_picker(picker: &gtk::ComboBoxText, contacts: &[contact_card::ContactCard]) {
    picker.remove_all();
    for contact in contacts.iter().filter(|card| card.is_pear_compatible()) {
        picker.append_text(&contact_label(contact));
    }
    if !contacts
        .iter()
        .filter(|card| card.is_pear_compatible())
        .collect::<Vec<_>>()
        .is_empty()
    {
        picker.set_active(Some(0));
    }
}

fn selected_contact(
    picker: &gtk::ComboBoxText,
    contacts: &[contact_card::ContactCard],
) -> Option<contact_card::ContactCard> {
    let selected = picker.active_text()?.to_string();
    contacts
        .iter()
        .find(|card| card.is_pear_compatible() && contact_label(card) == selected)
        .cloned()
}

fn append_chat_line(view: &gtk::TextView, sender: &str, message: &str) {
    let buffer = view.buffer();
    let mut end = buffer.end_iter();
    buffer.insert(&mut end, &format!("{sender}: {message}\n"));
}

fn prepend_chat_line(view: &gtk::TextView, sender: &str, message: &str) {
    let buffer = view.buffer();
    let mut start = buffer.start_iter();
    buffer.insert(&mut start, &format!("{sender}: {message}\n"));
}
