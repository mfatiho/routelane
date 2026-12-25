//! The app's drawn figures: quota bar, week bars and the usage chart.
//!
//! One blue carries usage everywhere. Amber is kept for "above the daily
//! share" and always comes with a legend entry. Text keeps the text colour.
use super::usage_widgets::{
    axis_label, daily_limit, date_range, format_bytes, format_gb, format_rate,
};
use crate::ui::i18n::LanguageTexts;
use gtk4::{self as gtk, prelude::*};
use libadwaita as adw;
use routelane::{
    config::Language,
    usage::service::{LaneUsage, QuotaStatus},
};
use std::{
    cell::{Cell, RefCell},
    f64::consts::PI,
    rc::Rc,
};

type Rgb = (f64, f64, f64);

/// Colours checked for contrast and colour-blind separation on Adwaita's light
/// and dark surfaces. The theme accent is not used: some distributions make it
/// orange, which would read as the warning.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ink {
    Usage,
    Upload,
    Over,
}
impl Ink {
    fn rgb(self) -> Rgb {
        let dark = adw::StyleManager::default().is_dark();
        let (r, g, b) = match (self, dark) {
            (Self::Usage, false) => (0x25, 0x7d, 0xe0),
            (Self::Usage, true) => (0x33, 0x8c, 0xed),
            (Self::Upload, false) => (0x00, 0xb8, 0x94),
            (Self::Upload, true) => (0x00, 0xa8, 0x88),
            (Self::Over, false) => (0xe5, 0xa5, 0x0a),
            (Self::Over, true) => (0xc7, 0x8d, 0x08),
        };
        (
            f64::from(r) / 255.0,
            f64::from(g) / 255.0,
            f64::from(b) / 255.0,
        )
    }
    fn set(self, cr: &gtk::cairo::Context, alpha: f64) {
        let (r, g, b) = self.rgb();
        cr.set_source_rgba(r, g, b, alpha);
    }
}

fn set_foreground(widget: &gtk::DrawingArea, cr: &gtk::cairo::Context, alpha: f64) {
    let color = widget.style_context().color();
    cr.set_source_rgba(
        f64::from(color.red()),
        f64::from(color.green()),
        f64::from(color.blue()),
        f64::from(color.alpha()) * alpha,
    );
}

/// Draws small text with the interface font. `align` is 0 for left, 0.5 for
/// centred and 1 for right of `x`; `y` is the vertical middle.
fn draw_text(
    widget: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    text: &str,
    (x, y): (f64, f64),
    align: f64,
    alpha: f64,
) {
    let layout = small_text(widget, text);
    let (width, height) = layout.pixel_size();
    cr.push_group();
    gtk::render_layout(
        &widget.style_context(),
        cr,
        x - f64::from(width) * align,
        y - f64::from(height) / 2.0,
        &layout,
    );
    let _ = cr.pop_group_to_source();
    let _ = cr.paint_with_alpha(alpha);
}
fn small_text(widget: &gtk::DrawingArea, text: &str) -> gtk::pango::Layout {
    let layout = widget.create_pango_layout(Some(text));
    let attributes = gtk::pango::AttrList::new();
    attributes.insert(gtk::pango::AttrFloat::new_scale(0.82));
    layout.set_attributes(Some(&attributes));
    layout
}

/// A bar with rounded ends, whatever its width.
fn rounded_bar(cr: &gtk::cairo::Context, width: f64, height: f64) {
    let radius = (height / 2.0).min(width / 2.0);
    cr.new_sub_path();
    cr.arc(width - radius, radius, radius, -PI / 2.0, PI / 2.0);
    cr.arc(radius, radius, radius, PI / 2.0, 3.0 * PI / 2.0);
    cr.close_path();
}

/// A column with a rounded top and a square foot.
fn column(cr: &gtk::cairo::Context, x: f64, top: f64, width: f64, height: f64, radius: f64) {
    let radius = radius.min(width / 2.0).min(height);
    cr.new_sub_path();
    cr.arc(x + radius, top + radius, radius, PI, 1.5 * PI);
    cr.arc(x + width - radius, top + radius, radius, 1.5 * PI, 2.0 * PI);
    cr.line_to(x + width, top + height);
    cr.line_to(x, top + height);
    cr.close_path();
}

pub struct QuotaBar {
    pub area: gtk::DrawingArea,
}
impl QuotaBar {
    pub fn new(quota: &QuotaStatus, language: Language) -> Self {
        let area = gtk::DrawingArea::new();
        area.set_content_width(120);
        area.set_content_height(8);
        area.set_hexpand(true);
        let fraction = quota.used_bytes as f64 / quota.settings.limit_bytes.max(1) as f64;
        let warn = f64::from(quota.settings.warn_percent) / 100.0;
        let label = language
            .texts()
            .usage
            .quota_badge
            .replace("{percent}", &(fraction * 100.0).round().to_string());
        area.update_property(&[gtk::accessible::Property::Label(&label)]);
        area.set_draw_func(move |widget, cr: &gtk::cairo::Context, width, height| {
            let (width, height) = (f64::from(width), f64::from(height));
            set_foreground(widget, cr, 0.12);
            rounded_bar(cr, width, height);
            let _ = cr.fill();
            if fraction > 0.0 {
                if fraction >= 1.0 {
                    let error = widget
                        .style_context()
                        .lookup_color("error_color")
                        .unwrap_or_else(|| gtk::gdk::RGBA::new(0.88, 0.11, 0.14, 1.0));
                    cr.set_source_rgb(
                        f64::from(error.red()),
                        f64::from(error.green()),
                        f64::from(error.blue()),
                    );
                } else if fraction >= warn {
                    Ink::Over.set(cr, 1.0);
                } else {
                    Ink::Usage.set(cr, 1.0);
                }
                // A little usage is still a visible dot.
                rounded_bar(cr, (width * fraction.min(1.0)).max(height), height);
                let _ = cr.fill();
            }
            // The warning threshold, until it is passed.
            if fraction < warn {
                set_foreground(widget, cr, 0.55);
                cr.rectangle((width * warn).min(width - 2.0) - 1.0, 0.0, 2.0, height);
                let _ = cr.fill();
            }
        });
        Self { area }
    }
}

/// The last seven days as small columns; today stands out. The totals are
/// always written next to it.
pub fn week_bars(usage: &LaneUsage) -> Option<gtk::DrawingArea> {
    let days = usage.daily[usage.daily.len().saturating_sub(7)..]
        .iter()
        .map(|(_, day)| day.rx.saturating_add(day.tx) as f64)
        .collect::<Vec<_>>();
    let max = days.iter().copied().fold(0.0, f64::max);
    if max <= 0.0 {
        return None;
    }
    let area = gtk::DrawingArea::builder()
        .content_width(82)
        .content_height(22)
        .halign(gtk::Align::End)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    area.set_draw_func(move |widget, cr: &gtk::cairo::Context, width, height| {
        let (width, height) = (f64::from(width), f64::from(height));
        let step = 12.0;
        let left = width - step * days.len() as f64 + 2.0;
        for (index, day) in days.iter().enumerate() {
            let x = left + index as f64 * step;
            if *day <= 0.0 {
                set_foreground(widget, cr, 0.2);
                cr.rectangle(x, height - 1.0, 10.0, 1.0);
            } else {
                let today = index + 1 == days.len();
                Ink::Usage.set(cr, if today { 1.0 } else { 0.45 });
                let bar = (day / max * height).max(2.0);
                column(cr, x, height - bar, 10.0, bar, 2.0);
            }
            let _ = cr.fill();
        }
    });
    Some(area)
}

/// Clean, evenly spaced values from zero to at least the largest one.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Axis {
    step: f64,
    steps: usize,
}
impl Axis {
    fn new(max: f64) -> Self {
        let raw = max / 4.0;
        let magnitude = 10f64.powf(raw.log10().floor());
        let step = [1.0, 2.0, 2.5, 5.0, 10.0]
            .map(|factor| factor * magnitude)
            .into_iter()
            .find(|step| *step >= raw * (1.0 - 1e-9))
            .unwrap_or(10.0 * magnitude);
        Self {
            step,
            steps: ((max / step - 1e-9).ceil() as usize).max(1),
        }
    }
    fn top(self) -> f64 {
        self.step * self.steps as f64
    }
}

/// Every how many days a date fits under the columns.
fn label_every(step: f64, label: f64) -> usize {
    ((label / step.max(1.0)).ceil() as usize).max(1)
}

/// The column or sample under the pointer.
fn index_at(x: f64, left: f64, width: f64, count: usize) -> Option<usize> {
    let position = (x - left) / width;
    (count > 0 && (0.0..1.0).contains(&position))
        .then(|| ((position * count as f64) as usize).min(count - 1))
}

fn chart_limit(lane: &LaneUsage, mode: ChartMode) -> Option<f64> {
    lane.quota
        .as_ref()
        .filter(|quota| mode == ChartMode::Period && quota.settings.enabled)
        .zip(lane.daily.last())
        .map(|(quota, (today, _))| daily_limit(quota, *today))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ChartMode {
    Period,
    LastSevenDays,
    LiveRate,
}

/// Samples in the live view, one a second.
const LIVE_SAMPLES: usize = 60;

struct ChartState {
    lane: RefCell<Option<LaneUsage>>,
    mode: Cell<ChartMode>,
    hover: Cell<Option<usize>>,
    /// Left edge and width of the plot as last drawn, for the pointer.
    plot: Cell<(f64, f64)>,
    language: Language,
}
impl ChartState {
    fn days<'a>(&self, lane: &'a LaneUsage) -> &'a [DayUsage] {
        if self.mode.get() == ChartMode::LastSevenDays {
            &lane.daily[lane.daily.len().saturating_sub(7)..]
        } else {
            &lane.daily
        }
    }
    fn count(&self) -> usize {
        match (self.lane.borrow().as_ref(), self.mode.get()) {
            (None, _) => 0,
            (Some(_), ChartMode::LiveRate) => LIVE_SAMPLES,
            (Some(lane), _) => self.days(lane).len(),
        }
    }
    /// What the pointer rests on, in words.
    fn describe(&self, index: usize) -> Option<String> {
        let lane = self.lane.borrow();
        let lane = lane.as_ref()?;
        let texts = self.language.texts().usage;
        if self.mode.get() == ChartMode::LiveRate {
            let sample = index.checked_sub(LIVE_SAMPLES.checked_sub(lane.recent_rates.len())?)?;
            let rate = lane.recent_rates.get(sample)?;
            let ago = LIVE_SAMPLES - 1 - index;
            return Some(format!(
                "{}\n↓ {}  ↑ {}",
                if ago == 0 {
                    texts.now.to_owned()
                } else {
                    texts.seconds_ago.replace("{n}", &ago.to_string())
                },
                format_rate(rate.rx_per_second, self.language),
                format_rate(rate.tx_per_second, self.language),
            ));
        }
        let (date, day) = self.days(lane).get(index)?;
        Some(format!(
            "{}\n{}\n↓ {}  ↑ {}",
            date_range(*date, *date, self.language),
            format_bytes(day.rx.saturating_add(day.tx), self.language),
            format_bytes(day.rx, self.language),
            format_bytes(day.tx, self.language),
        ))
    }
}
type DayUsage = (routelane::usage::LocalDate, routelane::usage::UsageTotals);

pub struct UsageChart {
    pub area: gtk::DrawingArea,
    pub summary: gtk::Label,
    pub legend: gtk::Box,
    state: Rc<ChartState>,
}
impl UsageChart {
    pub fn new(language: Language) -> Self {
        let area = gtk::DrawingArea::new();
        area.set_content_width(320);
        area.set_content_height(220);
        area.set_hexpand(true);
        let legend = gtk::Box::new(gtk::Orientation::Horizontal, 18);
        legend.set_visible(false);
        let summary = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .build();
        summary.add_css_class("dim-label");
        let state = Rc::new(ChartState {
            lane: RefCell::new(None),
            mode: Cell::new(ChartMode::Period),
            hover: Cell::new(None),
            plot: Cell::new((0.0, 1.0)),
            language,
        });
        let shown = state.clone();
        area.set_draw_func(move |widget, cr: &gtk::cairo::Context, width, height| {
            let lane = shown.lane.borrow();
            let Some(lane) = lane.as_ref() else {
                return;
            };
            let size = (f64::from(width), f64::from(height));
            if shown.mode.get() == ChartMode::LiveRate {
                draw_live(widget, cr, size, &shown, lane);
            } else {
                draw_days(widget, cr, size, &shown, lane);
            }
        });
        let motion = gtk::EventControllerMotion::new();
        let set_hover = {
            let state = state.clone();
            let area = area.downgrade();
            move |hover: Option<usize>| {
                if state.hover.replace(hover) != hover {
                    if let Some(area) = area.upgrade() {
                        area.queue_draw();
                    }
                }
            }
        };
        let pointer = state.clone();
        let hover = set_hover.clone();
        motion.connect_motion(move |_, x, _| {
            let (left, width) = pointer.plot.get();
            hover(index_at(x, left, width, pointer.count()));
        });
        motion.connect_leave(move |_| set_hover(None));
        area.add_controller(&motion);
        area.set_has_tooltip(true);
        let tip = state.clone();
        area.connect_query_tooltip(move |_, x, _, _, tooltip| {
            let (left, width) = tip.plot.get();
            let text = index_at(f64::from(x), left, width, tip.count())
                .and_then(|index| tip.describe(index));
            tooltip.set_text(text.as_deref());
            text.is_some()
        });
        let chart = Self {
            area,
            summary,
            legend,
            state,
        };
        chart.refresh();
        chart
    }
    pub fn update(&self, lane: Option<LaneUsage>) {
        *self.state.lane.borrow_mut() = lane;
        self.refresh();
    }
    pub fn set_mode(&self, mode: ChartMode) {
        self.state.mode.set(mode);
        self.state.hover.set(None);
        self.refresh();
    }

    fn refresh(&self) {
        self.update_legend();
        self.update_label();
        self.area.queue_draw();
    }

    fn update_legend(&self) {
        while let Some(child) = self.legend.first_child() {
            self.legend.remove(&child);
        }
        let language = self.state.language;
        let texts = language.texts();
        let lane = self.state.lane.borrow();
        let mode = self.state.mode.get();
        let mut entries: Vec<(Swatch, String, Option<&str>)> = vec![];
        if let Some(lane) = lane.as_ref() {
            if let Some(limit) = chart_limit(lane, mode) {
                entries.push((
                    Swatch::Fill(Ink::Usage),
                    texts.usage.daily_usage.into(),
                    None,
                ));
                entries.push((
                    Swatch::Fill(Ink::Over),
                    texts.usage.above_share.into(),
                    None,
                ));
                entries.push((
                    Swatch::Dashes,
                    texts
                        .usage
                        .daily_share
                        .replace("{value}", &format_bytes(limit as u64, language)),
                    Some(texts.ux.chart_legend),
                ));
            } else if mode == ChartMode::LiveRate {
                let rate = lane.rate.as_ref();
                for (ink, name, value) in [
                    (
                        Ink::Usage,
                        texts.usage.download,
                        rate.map(|rate| rate.rx_per_second),
                    ),
                    (
                        Ink::Upload,
                        texts.usage.upload,
                        rate.map(|rate| rate.tx_per_second),
                    ),
                ] {
                    let value = value.map_or("—".into(), |value| format_rate(value, language));
                    entries.push((Swatch::Line(ink), format!("{name}  {value}"), None));
                }
            }
        }
        self.legend.set_visible(!entries.is_empty());
        for (swatch, text, tooltip) in entries {
            let entry = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            entry.append(&swatch.widget());
            let label = gtk::Label::builder()
                .label(&text)
                .wrap(true)
                .xalign(0.0)
                .build();
            label.add_css_class("caption");
            entry.append(&label);
            entry.set_tooltip_text(tooltip);
            self.legend.append(&entry);
        }
    }

    fn update_label(&self) {
        let language = self.state.language;
        let texts = language.texts();
        let lane = self.state.lane.borrow();
        if self.state.mode.get() == ChartMode::LiveRate {
            self.area
                .update_property(&[gtk::accessible::Property::Label(
                    texts.usage.rate_chart_label,
                )]);
            self.summary.set_label(texts.usage.rate_chart_label);
            return;
        }
        let days = lane.as_ref().map_or(&[][..], |lane| self.state.days(lane));
        let peak = days
            .iter()
            .max_by_key(|(_, day)| day.rx.saturating_add(day.tx));
        let peak_bytes = peak.map_or(0, |(_, day)| day.rx.saturating_add(day.tx));
        let label = texts
            .usage
            .chart_label
            .replace(
                "{day}",
                &peak.map_or_else(|| "—".into(), |(day, _)| date_range(*day, *day, language)),
            )
            .replace("{value}", &format_gb(peak_bytes, language));
        self.area
            .update_property(&[gtk::accessible::Property::Label(&label)]);
        let caption = match (days.first(), days.last()) {
            (Some((first, _)), Some((last, _))) => texts
                .dashboard
                .history_summary
                .replace("{range}", &date_range(*first, *last, language))
                .replace("{value}", &format_bytes(peak_bytes, language)),
            _ => texts.dashboard.usage_empty.into(),
        };
        self.summary.set_label(&caption);
    }
}

#[derive(Clone, Copy)]
enum Swatch {
    Fill(Ink),
    Line(Ink),
    Dashes,
}
impl Swatch {
    fn widget(self) -> gtk::DrawingArea {
        let area = gtk::DrawingArea::builder()
            .content_width(if matches!(self, Self::Fill(_)) {
                10
            } else {
                16
            })
            .content_height(10)
            .valign(gtk::Align::Center)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        area.set_draw_func(move |widget, cr: &gtk::cairo::Context, width, height| {
            let (width, height) = (f64::from(width), f64::from(height));
            match self {
                Self::Fill(ink) => {
                    ink.set(cr, 1.0);
                    column(cr, 0.0, 0.0, width, height, 2.0);
                    let _ = cr.fill();
                }
                Self::Line(ink) => {
                    ink.set(cr, 1.0);
                    cr.set_line_width(2.0);
                    cr.set_line_cap(gtk::cairo::LineCap::Round);
                    cr.move_to(1.0, height / 2.0);
                    cr.line_to(width - 1.0, height / 2.0);
                    let _ = cr.stroke();
                }
                Self::Dashes => {
                    set_foreground(widget, cr, 0.7);
                    cr.set_line_width(1.5);
                    cr.set_dash(&[6.0, 4.0], 0.0);
                    cr.move_to(0.0, height / 2.0);
                    cr.line_to(width, height / 2.0);
                    let _ = cr.stroke();
                }
            }
        });
        area
    }
}

/// The plot inside the axis labels.
struct Plot {
    left: f64,
    top: f64,
    width: f64,
    height: f64,
    axis: Axis,
}
impl Plot {
    fn y(&self, value: f64) -> f64 {
        self.top + self.height * (1.0 - value / self.axis.top())
    }
}

/// Grid lines with their values on the left; returns the space for the data.
fn draw_axis(
    widget: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    (width, height): (f64, f64),
    axis: Axis,
    state: &ChartState,
) -> Plot {
    let per_second = state.mode.get() == ChartMode::LiveRate;
    let labels = (0..=axis.steps)
        .map(|tick| {
            axis_label(
                axis.step * tick as f64,
                axis.top(),
                per_second,
                state.language,
            )
        })
        .collect::<Vec<_>>();
    let gutter = labels
        .iter()
        .map(|label| small_text(widget, label).pixel_size().0)
        .max()
        .map_or(0.0, f64::from);
    let plot = Plot {
        left: gutter + 10.0,
        top: 10.0,
        width: (width - gutter - 14.0).max(1.0),
        height: (height - 34.0).max(1.0),
        axis,
    };
    cr.set_line_width(1.0);
    for (tick, label) in labels.iter().enumerate() {
        let y = plot.y(axis.step * tick as f64);
        set_foreground(widget, cr, if tick == 0 { 0.3 } else { 0.1 });
        // On the pixel grid, so a hairline stays one pixel.
        cr.move_to(plot.left, y.round() + 0.5);
        cr.line_to(plot.left + plot.width, y.round() + 0.5);
        let _ = cr.stroke();
        draw_text(widget, cr, label, (gutter, y), 1.0, 0.6);
    }
    state.plot.set((plot.left, plot.width));
    plot
}

fn draw_days(
    widget: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    size: (f64, f64),
    state: &ChartState,
    lane: &LaneUsage,
) {
    let days = state.days(lane);
    let limit = chart_limit(lane, state.mode.get());
    let total = |index: usize| {
        let (_, day): &DayUsage = &days[index];
        day.rx.saturating_add(day.tx) as f64
    };
    let max = (0..days.len())
        .map(total)
        .fold(limit.unwrap_or(0.0), f64::max);
    // An unused connection still gets a readable scale.
    let axis = Axis::new(if max > 0.0 { max } else { 1e9 });
    let plot = draw_axis(widget, cr, size, axis, state);
    let step = plot.width / days.len().max(1) as f64;
    let bar = (step - 2.0).clamp(1.0, 24.0);
    let floor = plot.y(0.0);
    let every = label_every(
        step,
        f64::from(small_text(widget, "30").pixel_size().0) + 10.0,
    );
    for (index, (date, _)) in days.iter().enumerate() {
        let slot = plot.left + index as f64 * step;
        let x = slot + (step - bar) / 2.0;
        if state.hover.get() == Some(index) {
            set_foreground(widget, cr, 0.07);
            cr.rectangle(slot, plot.top, step, plot.height);
            let _ = cr.fill();
        }
        let value = total(index);
        if value > 0.0 {
            let top = plot.y(value).min(floor - 2.0);
            match limit.filter(|limit| value > *limit) {
                // Only the part above the daily share stands out.
                Some(limit) => {
                    let split = plot.y(limit);
                    Ink::Usage.set(cr, 1.0);
                    cr.rectangle(x, split + 1.0, bar, (floor - split - 1.0).max(0.0));
                    let _ = cr.fill();
                    Ink::Over.set(cr, 1.0);
                    column(cr, x, top, bar, (split - 1.0 - top).max(1.0), 4.0);
                    let _ = cr.fill();
                }
                None => {
                    Ink::Usage.set(cr, 1.0);
                    column(cr, x, top, bar, floor - top, 4.0);
                    let _ = cr.fill();
                }
            }
        }
        // Counted from today, so today always has its date.
        let last = index + 1 == days.len();
        if (days.len() - 1 - index).is_multiple_of(every) {
            draw_text(
                widget,
                cr,
                &date.day.to_string(),
                (slot + step / 2.0, floor + 14.0),
                0.5,
                if last { 1.0 } else { 0.6 },
            );
        }
    }
    if let Some(limit) = limit {
        set_foreground(widget, cr, 0.7);
        cr.set_line_width(1.5);
        cr.set_dash(&[6.0, 4.0], 0.0);
        cr.move_to(plot.left, plot.y(limit));
        cr.line_to(plot.left + plot.width, plot.y(limit));
        let _ = cr.stroke();
        cr.set_dash(&[], 0.0);
    }
}

fn draw_live(
    widget: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    size: (f64, f64),
    state: &ChartState,
    lane: &LaneUsage,
) {
    let rates = &lane.recent_rates[lane.recent_rates.len().saturating_sub(LIVE_SAMPLES)..];
    let max = rates
        .iter()
        .map(|rate| rate.rx_per_second.max(rate.tx_per_second))
        .max()
        .unwrap_or(0)
        // Background chatter should not fill the chart.
        .max(100_000) as f64;
    let plot = draw_axis(widget, cr, size, Axis::new(max), state);
    let floor = plot.y(0.0);
    // The newest sample is always at the right edge.
    let first = LIVE_SAMPLES - rates.len();
    let x =
        |index: usize| plot.left + (first + index) as f64 / (LIVE_SAMPLES - 1) as f64 * plot.width;
    let texts = state.language.texts().usage;
    draw_text(
        widget,
        cr,
        &texts
            .seconds_ago
            .replace("{n}", &(LIVE_SAMPLES - 1).to_string()),
        (plot.left, floor + 14.0),
        0.0,
        0.6,
    );
    draw_text(
        widget,
        cr,
        texts.now,
        (plot.left + plot.width, floor + 14.0),
        1.0,
        0.6,
    );
    if rates.is_empty() {
        return;
    }
    if let Some(hover) = state.hover.get().filter(|hover| *hover >= first) {
        set_foreground(widget, cr, 0.35);
        cr.set_line_width(1.0);
        let x = x(hover - first).round() + 0.5;
        cr.move_to(x, plot.top);
        cr.line_to(x, floor);
        let _ = cr.stroke();
    }
    for (ink, download) in [(Ink::Usage, true), (Ink::Upload, false)] {
        let value = |index: usize| {
            plot.y(if download {
                rates[index].rx_per_second
            } else {
                rates[index].tx_per_second
            } as f64)
        };
        let trace = || {
            cr.move_to(x(0), value(0));
            for index in 1..rates.len() {
                cr.line_to(x(index), value(index));
            }
        };
        ink.set(cr, 0.1);
        trace();
        cr.line_to(x(rates.len() - 1), floor);
        cr.line_to(x(0), floor);
        cr.close_path();
        let _ = cr.fill();
        ink.set(cr, 1.0);
        cr.set_line_width(2.0);
        cr.set_line_join(gtk::cairo::LineJoin::Round);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        trace();
        let _ = cr.stroke();
        cr.arc(
            x(rates.len() - 1),
            value(rates.len() - 1),
            4.0,
            0.0,
            2.0 * PI,
        );
        let _ = cr.fill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use routelane::usage::{quota::LaneQuota, LocalDate, UsageRate, UsageTotals};

    #[test]
    fn the_axis_has_few_clean_steps_that_cover_the_data() {
        for (max, step, steps) in [
            (1_200.0, 500.0, 3),
            (1_000.0, 250.0, 4),
            (8_100.0, 2_500.0, 4),
            (3.0, 1.0, 3),
            (0.7, 0.2, 4),
        ] {
            let axis = Axis::new(max);
            assert!((axis.step - step).abs() < 1e-9, "{max}: {axis:?}");
            assert_eq!(axis.steps, steps, "{max}");
            assert!(axis.top() >= max * (1.0 - 1e-9));
        }
    }

    #[test]
    fn dates_thin_out_instead_of_overlapping() {
        assert_eq!(label_every(60.0, 24.0), 1);
        assert_eq!(label_every(18.0, 24.0), 2);
        assert_eq!(label_every(7.0, 24.0), 4);
    }

    #[test]
    fn the_pointer_finds_its_column_only_inside_the_plot() {
        assert_eq!(index_at(49.0, 50.0, 100.0, 10), None);
        assert_eq!(index_at(50.0, 50.0, 100.0, 10), Some(0));
        assert_eq!(index_at(149.9, 50.0, 100.0, 10), Some(9));
        assert_eq!(index_at(150.0, 50.0, 100.0, 10), None);
        assert_eq!(index_at(60.0, 50.0, 100.0, 0), None);
    }

    fn lane() -> LaneUsage {
        LaneUsage {
            lane_id: "vinn".into(),
            interface: "usb0".into(),
            available: true,
            today: Default::default(),
            quota: None,
            daily: vec![(
                LocalDate::parse("2026-11-09").unwrap(),
                UsageTotals {
                    rx: 1_100_000_000,
                    tx: 100_000_000,
                },
            )],
            rate: None,
            recent_rates: vec![UsageRate {
                rx_per_second: 1_800_000,
                tx_per_second: 120_000,
            }],
        }
    }

    #[test]
    fn the_pointer_text_names_the_day_or_the_second() {
        let state = ChartState {
            lane: RefCell::new(Some(lane())),
            mode: Cell::new(ChartMode::Period),
            hover: Cell::new(None),
            plot: Cell::new((0.0, 1.0)),
            language: Language::Tr,
        };
        assert_eq!(
            state.describe(0).unwrap(),
            "9 Kasım 2026\n1,2 GB\n↓ 1,1 GB  ↑ 100 MB"
        );
        assert_eq!(state.describe(1), None);
        state.mode.set(ChartMode::LiveRate);
        assert_eq!(state.count(), LIVE_SAMPLES);
        assert_eq!(state.describe(59).unwrap(), "şimdi\n↓ 1,8 MB/s  ↑ 120 kB/s");
        assert_eq!(state.describe(10), None, "no sample was taken then");
    }

    #[test]
    fn the_daily_share_is_drawn_only_for_an_enabled_quota_period() {
        let quota = QuotaStatus {
            settings: LaneQuota {
                enabled: true,
                limit_bytes: 20_000_000_000,
                reset_day: 1,
                warn_percent: 80,
                stop_percent: routelane::usage::quota::DEFAULT_STOP_PERCENT,
                use_anyway: None,
            },
            period_start: LocalDate::parse("2026-11-01").unwrap(),
            next_reset: LocalDate::parse("2026-12-01").unwrap(),
            used_bytes: 12_400_000_000,
            measured: Default::default(),
        };
        let today = LocalDate::parse("2026-11-09").unwrap();
        let mut lane = lane();
        assert_eq!(chart_limit(&lane, ChartMode::Period), None);
        lane.quota = Some(quota.clone());
        assert_eq!(
            chart_limit(&lane, ChartMode::Period),
            Some(daily_limit(&quota, today))
        );
        assert_eq!(chart_limit(&lane, ChartMode::LastSevenDays), None);
        assert_eq!(chart_limit(&lane, ChartMode::LiveRate), None);
        lane.quota.as_mut().unwrap().settings.enabled = false;
        assert_eq!(chart_limit(&lane, ChartMode::Period), None);
        lane.quota.as_mut().unwrap().settings.enabled = true;
        lane.daily.clear();
        assert_eq!(chart_limit(&lane, ChartMode::Period), None);
    }
}
