//! The concentric [`menu`], with nested submenus.

use crate::Theme;
use triton_design::color::STATE_LAYER;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric;
use triton_design::shape::{SIZE, nested};
use triton_design::typography::TypeStyle;
use triton_engine::style::{Edges, Rgba};
use triton_engine::ui::{ClickHandler, Element, NodeKey, box_, icon, row, text};

use crate::surface::{DividerStyle, Orientation, divider, panel};

// ── Menu ─────────────────────────────────────────────────────────────────────

/// Inset between a menu panel's edge and its rows, giving the concentric
/// full-pill rows the board calls for.
const MENU_PAD: f32 = metric::menu::PAD;
/// Hover tint on menu rows (Containers board `.mi.hov`: `primary` at 16%).
const MENU_HOVER_ALPHA: f32 = metric::menu::HOVER_ALPHA;
/// Press tint sits one state-layer step stronger than hover.
const MENU_PRESS_ALPHA: f32 = metric::menu::PRESS_ALPHA;
/// Gap between a parent menu's right edge and an open submenu panel.
const SUBMENU_GAP: f32 = metric::menu::SUBMENU_GAP;

/// Content and behavior of a [`menu`] panel.
pub struct Menu<M> {
    /// Hit-test key for the panel itself (padding clicks stop here, so a press
    /// started inside the menu can never release onto content beneath it).
    pub key: NodeKey,
    /// Fixed panel width in logical px; row content clips are the caller's
    /// concern (labels should stay short per the board grammar).
    pub width: f32,
    pub entries: Vec<MenuEntry<M>>,
    /// Key of the [`MenuItem`] whose `submenu` is currently expanded; when set
    /// the secondary Glass menu renders beside its row.
    pub open_submenu: Option<NodeKey>,
}

impl<M> Default for Menu<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            width: metric::menu::WIDTH,
            entries: Vec::new(),
            open_submenu: None,
        }
    }
}

impl<M> std::fmt::Debug for Menu<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Menu")
            .field("key", &self.key)
            .field("width", &self.width)
            .field("entries", &self.entries.len())
            .field("open_submenu", &self.open_submenu)
            .finish()
    }
}

/// One row of a [`menu`]: either an interactive [`MenuItem`] or a
/// [`Separator`](MenuEntry::Separator) hairline between sections.
pub enum MenuEntry<M> {
    Item(MenuItem<M>),
    /// 1px [`divider`] in the on-glass tone, inset like the board's
    /// `margin: 6px 14px` rule.
    Separator,
}

impl<M> std::fmt::Debug for MenuEntry<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Item(item) => f.debug_tuple("Item").field(item).finish(),
            Self::Separator => f.write_str("Separator"),
        }
    }
}

/// Content and behavior of a single `.mi` menu row.
pub struct MenuItem<M> {
    /// Hit-test key — also matches against [`Menu::open_submenu`].
    pub key: NodeKey,
    /// Optional leading glyph (`on_surface_variant` per `.mi .t-ms`).
    pub icon: Option<Icon>,
    pub label: String,
    /// Right-aligned shortcut hint (`.mi .k`: JetBrains Mono,
    /// `on_surface_variant`).
    pub shortcut: Option<String>,
    /// Muted content and no click — M3 disabled alpha throughout.
    pub disabled: bool,
    /// Destructive entry (`error` content — the board's "Move to Trash" row).
    pub danger: bool,
    /// Nested menu spec; renders the secondary Glass panel beside this row
    /// when [`Menu::open_submenu`] names this item's `key`. Always paints the
    /// trailing `chevron_right` indicator.
    pub submenu: Option<Box<Menu<M>>>,
    /// Paints the chevron without a nested panel: the row leads to more that
    /// its owner shows in place (the tray's dbusmenu levels).
    pub leads_on: bool,
    /// `Some` on a check or radio entry; `Some(true)` paints a trailing check.
    pub checked: Option<bool>,
    /// The keyboard's cursor is on this row: it wears the hover tint.
    pub highlighted: bool,
    /// Item activation message; suppressed while `disabled`.
    pub on_click: Option<ClickHandler<M>>,
}

impl<M> Default for MenuItem<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            icon: None,
            label: String::new(),
            shortcut: None,
            disabled: false,
            danger: false,
            submenu: None,
            leads_on: false,
            checked: None,
            highlighted: false,
            on_click: None,
        }
    }
}

impl<M> std::fmt::Debug for MenuItem<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MenuItem")
            .field("key", &self.key)
            .field("icon", &self.icon)
            .field("label", &self.label)
            .field("shortcut", &self.shortcut)
            .field("disabled", &self.disabled)
            .field("danger", &self.danger)
            .field("submenu", &self.submenu.is_some())
            .field("leads_on", &self.leads_on)
            .field("checked", &self.checked)
            .field("highlighted", &self.highlighted)
            .field("on_click", &self.on_click.is_some())
            .finish()
    }
}

/// `.mi` context/dropdown menu: a Glass panel with a small inset, so rows
/// land on the concentric full-pill radius — hover paints
/// `primary` at 16% and press a step stronger.
///
/// The panel is [`Element::input_opaque`]: clicks on its padding cannot bleed
/// through to whatever the menu floats above. Nest menus by giving a
/// [`MenuItem`] a `submenu` spec and naming its key in
/// [`Menu::open_submenu`] — the secondary panel is the same widget, so submenus
/// compose to any depth.
pub fn menu<M: 'static>(theme: &Theme, spec: Menu<M>) -> Element<M> {
    crate::require_key(spec.key, "menu");
    let width = spec.width;
    panel(Material::Glass, metric::menu::RADIUS, theme)
        .id(spec.key)
        .w(width)
        .p(Edges::all(MENU_PAD))
        .input_opaque()
        .children(menu_rows(theme, width, spec.open_submenu, spec.entries))
}

/// A [`menu`]'s rows without its panel, for a card that holds a menu among
/// other things (the tray). `width` is the holder's, where an open submenu
/// panel goes; rows are pills as they would be `menu.pad` inside a menu.
pub fn menu_rows<M: 'static>(
    theme: &Theme,
    width: f32,
    open_submenu: Option<NodeKey>,
    entries: Vec<MenuEntry<M>>,
) -> Vec<Element<M>> {
    let row_radius = nested(metric::menu::RADIUS, MENU_PAD);
    entries
        .into_iter()
        .map(|entry| match entry {
            MenuEntry::Separator => box_()
                .w_full()
                .px(metric::menu::SEPARATOR_X)
                .py(metric::menu::SEPARATOR_Y)
                .child(divider(
                    Orientation::Horizontal,
                    DividerStyle::OnGlass,
                    theme,
                )),
            MenuEntry::Item(item) => menu_row(item, open_submenu, width, row_radius, theme),
        })
        .collect()
}

fn menu_row<M: 'static>(
    item: MenuItem<M>,
    open_submenu: Option<NodeKey>,
    menu_width: f32,
    row_radius: f32,
    theme: &Theme,
) -> Element<M> {
    let MenuItem {
        key,
        icon: lead,
        label,
        shortcut,
        disabled,
        danger,
        submenu,
        leads_on,
        checked,
        highlighted,
        on_click,
    } = item;
    crate::require_key(key, "menu item");
    let s = &theme.scheme;
    let has_submenu = submenu.is_some();
    let trail = if has_submenu || leads_on {
        Some(Icon::ChevronRight)
    } else if checked == Some(true) {
        Some(Icon::Check)
    } else {
        None
    };
    let is_open = has_submenu && open_submenu == Some(key);

    let (label_c, detail_c) = if disabled {
        let muted = Rgba::from_color(s.on_surface).with_alpha(STATE_LAYER.disabled_content);
        (muted, muted)
    } else if danger {
        let error = Rgba::from_color(s.error);
        (error, error)
    } else {
        (
            Rgba::from_color(s.on_surface),
            Rgba::from_color(s.on_surface_variant),
        )
    };

    let mut el = row()
        .id(key)
        .w_full()
        .h(metric::menu::ROW)
        .px(metric::menu::ROW_PAD)
        .gap(metric::menu::GAP)
        .items_center()
        .rounded(row_radius)
        .smoothing(0.0) // full-pill rows keep true semicircular ends
        .child_opt(lead.map(|g| icon(g, IconStyle::Outlined, SIZE.icon_m, detail_c)))
        .child(
            row()
                .flex_1()
                .min_w(0.0)
                .child(text(label, TypeStyle::LABEL_M, label_c).truncate()),
        )
        .child_opt(shortcut.map(|sc| text(sc, TypeStyle::MONO, detail_c)))
        .child_opt(trail.map(|glyph| icon(glyph, IconStyle::Outlined, SIZE.icon_m, detail_c)));

    let hover = Rgba::from_color(s.primary).with_alpha(MENU_HOVER_ALPHA);
    if highlighted && !disabled {
        el = el.bg(hover);
    }
    if !disabled {
        // `input_opaque` keeps the row hit-visible for hover/press feedback
        // even without a click handler (submenu parents), and a press started
        // on it can never release onto content beneath the menu.
        el = el
            .input_opaque()
            .hover_bg(hover)
            .press_bg(Rgba::from_color(s.primary).with_alpha(MENU_PRESS_ALPHA));
        if let Some(click) = on_click {
            el = el.on_click(click);
        }
    }

    if is_open {
        // `submenu` presence is implied by `is_open`; `let-else` keeps the
        // invariant local instead of reaching for `Option` unwraps.
        let Some(sub) = submenu else { return el };
        let sub_panel = menu(theme, *sub)
            .absolute()
            .inset_xy(menu_width - MENU_PAD + SUBMENU_GAP, -MENU_PAD);
        return box_().w_full().child(el).child(sub_panel);
    }
    el
}
