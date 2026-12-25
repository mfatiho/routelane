use crate::ui::i18n::Texts;
use gtk4::{self as gtk, prelude::*};
use libadwaita::{self as adw, prelude::*};
use std::{cell::Cell, rc::Rc};

#[derive(Clone)]
pub struct Form {
    pub dialog: adw::Window,
    pub fields: gtk::Box,
    pub submit: gtk::Button,
    pub cancel: gtk::Button,
    pub feedback: gtk::Label,
    submitting: Rc<Cell<bool>>,
}

impl Form {
    pub fn new(parent: &adw::ApplicationWindow, title: &str, texts: Texts) -> Self {
        let dialog = adw::Window::builder()
            .title(title)
            .transient_for(parent)
            .modal(true)
            .default_width(480)
            .build();
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_top(24)
            .margin_bottom(12)
            .margin_start(24)
            .margin_end(24)
            .build();
        let fields = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let feedback = gtk::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .build();
        feedback.add_css_class("error");
        feedback.set_widget_name("form-feedback");
        // GNOME form pattern: the title names what is edited, with Cancel and
        // Save on either side, always in view.
        let header = adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .title_widget(&adw::WindowTitle::new(title, ""))
            .build();
        let cancel = gtk::Button::with_label(texts.cancel);
        let submit = gtk::Button::with_label(texts.ux.save);
        submit.add_css_class("suggested-action");
        header.pack_start(&cancel);
        header.pack_end(&submit);
        body.append(&fields);
        // Fields scroll when the window is short; the form error stays pinned
        // below them so it is never pushed out of view.
        feedback.set_margin_start(24);
        feedback.set_margin_end(24);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .vexpand(true)
            .child(&body)
            .build();
        // The error line has a slot of one text line from the start, so an
        // error appearing does not shrink the fields: a mapped window does not
        // reliably grow to a larger minimum height.
        let probe = gtk::Label::new(Some("Ag"));
        probe.add_css_class("error");
        let feedback_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        feedback_slot.set_size_request(-1, probe.measure(gtk::Orientation::Vertical, -1).1);
        feedback_slot.set_margin_bottom(12);
        feedback_slot.append(&feedback);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&header);
        content.append(&scroll);
        content.append(&feedback_slot);
        dialog.set_content(Some(&content));
        dialog.set_default_widget(Some(&submit));
        let close = dialog.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(close) = close.upgrade() {
                close.close();
            }
        });
        let keys = gtk::EventControllerKey::new();
        let close = dialog.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk::gdk::Key::Escape {
                if let Some(close) = close.upgrade() {
                    close.close();
                }
                glib::signal::Inhibit(true)
            } else {
                glib::signal::Inhibit(false)
            }
        });
        dialog.add_controller(&keys);
        let previous = gtk::prelude::GtkWindowExt::focus(parent).map(|widget| widget.downgrade());
        dialog.connect_close_request(move |_| {
            if let Some(widget) = previous.as_ref().and_then(|widget| widget.upgrade()) {
                if widget.is_sensitive() {
                    widget.grab_focus();
                }
            }
            glib::signal::Inhibit(false)
        });
        Self {
            dialog,
            fields,
            submit,
            cancel,
            feedback,
            submitting: Rc::new(Cell::new(false)),
        }
    }
    /// A caption and its control, kept close so each pair reads as one field.
    pub fn field(&self, label: &str, widget: &impl IsA<gtk::Widget>) {
        let group = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let caption = gtk::Label::builder()
            .label(label)
            .xalign(0.0)
            .wrap(true)
            .build();
        caption.add_css_class("heading");
        caption.set_mnemonic_widget(Some(widget));
        widget.upcast_ref::<gtk::Widget>().update_relation(&[
            gtk::accessible::Relation::LabelledBy(&[caption.upcast_ref()]),
        ]);
        group.append(&caption);
        group.append(widget);
        self.fields.append(&group);
    }

    /// An on/off setting: the text and its switch share one line.
    pub fn switch(&self, label: &str, switch: &gtk::Switch) {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let caption = gtk::Label::builder()
            .label(label)
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .build();
        caption.add_css_class("heading");
        caption.set_mnemonic_widget(Some(switch));
        switch.set_valign(gtk::Align::Center);
        switch.update_relation(&[gtk::accessible::Relation::LabelledBy(&[
            caption.upcast_ref()
        ])]);
        row.append(&caption);
        row.append(switch);
        self.fields.append(&row);
    }

    /// Explains consequences without competing with the fields.
    pub fn note(&self, text: &str) {
        let note = gtk::Label::builder()
            .label(text)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(0.0)
            .build();
        note.add_css_class("dim-label");
        self.fields.append(&note);
    }
    pub fn begin_submit(&self) -> bool {
        if !self.dialog.is_visible() || !self.submit.is_sensitive() || self.submitting.replace(true)
        {
            return false;
        }
        self.submit.set_sensitive(false);
        true
    }
    /// The form stays open after a successful submit.
    pub fn finish_submit(&self) {
        self.submitting.set(false);
        self.submit.set_sensitive(true);
        self.feedback.set_visible(false);
    }
    pub fn disconnect_on_close(&self, handler: glib::SignalHandlerId) {
        let button = self.submit.downgrade();
        let handler = std::cell::RefCell::new(Some(handler));
        self.dialog.connect_close_request(move |_| {
            if let (Some(button), Some(handler)) = (button.upgrade(), handler.borrow_mut().take()) {
                button.disconnect(handler);
            }
            glib::signal::Inhibit(false)
        });
    }
    pub fn error(&self, message: &str, focus: &impl IsA<gtk::Widget>) {
        self.finish_submit();
        self.feedback.set_label(message);
        self.feedback.set_visible(true);
        focus.grab_focus();
    }
}

/// A list whose first line asks for a choice: an empty GtkDropDown would show
/// an untranslated "(None)".
pub fn choice_model(prompt: &str, choices: &[&str]) -> gtk::StringList {
    let model = gtk::StringList::new(&[prompt]);
    for choice in choices {
        model.append(choice);
    }
    model
}

/// The entry for the choice at `index`; the prompt when nothing is chosen.
pub fn choice_entry(index: Option<usize>) -> u32 {
    index.map_or(0, |index| index as u32 + 1)
}

/// The chosen index, or `None` while the prompt is showing.
pub fn chosen(dropdown: &gtk::DropDown) -> Option<usize> {
    choice_index(dropdown.selected())
}

fn choice_index(entry: u32) -> Option<usize> {
    (entry != gtk::INVALID_LIST_POSITION)
        .then(|| (entry as usize).checked_sub(1))
        .flatten()
}

pub type MenuAction = (&'static str, bool, Rc<dyn Fn()>);

pub fn action_menu(texts: Texts, actions: Vec<MenuAction>) -> gtk::MenuButton {
    let menu = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .tooltip_text(texts.ux.more)
        .valign(gtk::Align::Center)
        .has_frame(false)
        .build();
    let popover = gtk::Popover::new();
    menu.update_property(&[gtk::accessible::Property::Label(texts.ux.more)]);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    for (label, enabled, action) in actions {
        let button = gtk::Button::with_label(label);
        button.set_sensitive(enabled);
        button.add_css_class("flat");
        let weak = popover.downgrade();
        button.connect_clicked(move |_| {
            if let Some(popover) = weak.upgrade() {
                popover.popdown();
            }
            action();
        });
        content.append(&button);
    }
    popover.set_child(Some(&content));
    menu.set_popover(Some(&popover));
    menu
}

pub fn menu_action(menu: &gtk::MenuButton, label: &str) -> Option<gtk::Button> {
    let content = menu.popover()?.child()?;
    let mut child = content.first_child();
    while let Some(widget) = child {
        if let Some(button) = widget.downcast_ref::<gtk::Button>() {
            if button.label().as_deref() == Some(label) {
                return Some(button.clone());
            }
        }
        child = widget.next_sibling();
    }
    None
}

pub fn wrap_button(button: &gtk::Button) {
    if let Some(label) = button
        .child()
        .and_then(|child| child.downcast::<gtk::Label>().ok())
    {
        label.set_wrap(true);
        label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        label.set_max_width_chars(24);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_is_never_taken_for_a_choice() {
        assert_eq!(choice_entry(None), 0);
        assert_eq!(choice_index(0), None);
        assert_eq!(choice_index(gtk::INVALID_LIST_POSITION), None);
        for index in 0..3 {
            assert_eq!(choice_index(choice_entry(Some(index))), Some(index));
        }
    }
}
