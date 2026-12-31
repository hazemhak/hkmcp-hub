//! The parts of windows, through UI Automation. Everything that is needed of a part comes with it in one call, and
//! parts that were found once are remembered and checked again before use.
use crate::{
    shared::{Fail, Res, fail},
    win,
};
use hkcua_protocol::Target;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, atomic::AtomicU32, atomic::Ordering},
};
use windows::{
    Win32::{
        Foundation::{HWND, POINT, RECT},
        System::{
            Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
            Variant::VARIANT,
        },
        UI::Accessibility::*,
    },
    core::{BSTR, Interface},
};

const ROLES: [(&str, UIA_CONTROLTYPE_ID); 40] = [
    ("button", UIA_ButtonControlTypeId),
    ("calendar", UIA_CalendarControlTypeId),
    ("checkbox", UIA_CheckBoxControlTypeId),
    ("combobox", UIA_ComboBoxControlTypeId),
    ("edit", UIA_EditControlTypeId),
    ("link", UIA_HyperlinkControlTypeId),
    ("image", UIA_ImageControlTypeId),
    ("listitem", UIA_ListItemControlTypeId),
    ("list", UIA_ListControlTypeId),
    ("menu", UIA_MenuControlTypeId),
    ("menubar", UIA_MenuBarControlTypeId),
    ("menuitem", UIA_MenuItemControlTypeId),
    ("progressbar", UIA_ProgressBarControlTypeId),
    ("radio", UIA_RadioButtonControlTypeId),
    ("scrollbar", UIA_ScrollBarControlTypeId),
    ("slider", UIA_SliderControlTypeId),
    ("spinner", UIA_SpinnerControlTypeId),
    ("statusbar", UIA_StatusBarControlTypeId),
    ("tab", UIA_TabControlTypeId),
    ("tabitem", UIA_TabItemControlTypeId),
    ("text", UIA_TextControlTypeId),
    ("toolbar", UIA_ToolBarControlTypeId),
    ("tooltip", UIA_ToolTipControlTypeId),
    ("tree", UIA_TreeControlTypeId),
    ("treeitem", UIA_TreeItemControlTypeId),
    ("custom", UIA_CustomControlTypeId),
    ("group", UIA_GroupControlTypeId),
    ("thumb", UIA_ThumbControlTypeId),
    ("grid", UIA_DataGridControlTypeId),
    ("row", UIA_DataItemControlTypeId),
    ("document", UIA_DocumentControlTypeId),
    ("splitbutton", UIA_SplitButtonControlTypeId),
    ("window", UIA_WindowControlTypeId),
    ("pane", UIA_PaneControlTypeId),
    ("header", UIA_HeaderControlTypeId),
    ("headeritem", UIA_HeaderItemControlTypeId),
    ("table", UIA_TableControlTypeId),
    ("titlebar", UIA_TitleBarControlTypeId),
    ("separator", UIA_SeparatorControlTypeId),
    ("appbar", UIA_AppBarControlTypeId),
];
fn role_name(id: UIA_CONTROLTYPE_ID) -> &'static str {
    ROLES.iter().find(|r| r.1 == id).map_or("custom", |r| r.0)
}
/// Control types for a role, also by the names that pages and models use.
fn role_ids(name: &str) -> Res<Vec<UIA_CONTROLTYPE_ID>> {
    let n: String = name.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect();
    let n = match n.as_str() {
        "textbox" | "textfield" | "input" | "field" | "searchbox" | "editor" => "edit",
        "hyperlink" => "link",
        "radiobutton" => "radio",
        "dropdown" | "select" | "listbox" => "combobox",
        "option" => "listitem",
        "label" | "statictext" => "text",
        "cell" | "dataitem" => "row",
        "dialog" => "window",
        "switch" | "toggle" => "checkbox",
        n => n,
    };
    let Some(r) = ROLES.iter().find(|r| r.0 == n) else {
        return fail(
            "invalid_request",
            format!("There is no role \"{name}\". Some are button, edit, checkbox, combobox, listitem, menuitem, tabitem, link and text."),
        );
    };
    Ok(match n {
        "edit" => vec![r.1, UIA_DocumentControlTypeId],
        "button" => vec![r.1, UIA_SplitButtonControlTypeId],
        "combobox" => vec![r.1, UIA_ListControlTypeId],
        // Modern programs build switches as buttons.
        "checkbox" => vec![r.1, UIA_ButtonControlTypeId],
        _ => vec![r.1],
    })
}
/// Kinds of parts that a person can do something with.
const USEFUL: [UIA_CONTROLTYPE_ID; 17] = [
    UIA_ButtonControlTypeId,
    UIA_CheckBoxControlTypeId,
    UIA_ComboBoxControlTypeId,
    UIA_EditControlTypeId,
    UIA_HyperlinkControlTypeId,
    UIA_ListItemControlTypeId,
    UIA_MenuItemControlTypeId,
    UIA_RadioButtonControlTypeId,
    UIA_SliderControlTypeId,
    UIA_SpinnerControlTypeId,
    UIA_TabItemControlTypeId,
    UIA_TreeItemControlTypeId,
    UIA_DataItemControlTypeId,
    UIA_DocumentControlTypeId,
    UIA_SplitButtonControlTypeId,
    UIA_HeaderItemControlTypeId,
    UIA_TextControlTypeId,
];

fn text(b: &BSTR) -> String {
    String::from_utf16_lossy(b)
}

#[derive(Debug, Clone)]
pub struct Element {
    e: IUIAutomationElement,
    pub window: HWND,
    pub name: String,
    pub role: UIA_CONTROLTYPE_ID,
    pub id: String,
    pub rect: RECT,
    pub enabled: bool,
    pub offscreen: bool,
    pub password: bool,
    pub value: Option<String>,
    pub on: Option<bool>,
    pub selected: bool,
}
// Objects of UI Automation may be used from every thread of the multithreaded apartment, and all threads that see
// them are in it.
unsafe impl Send for Element {}

impl Element {
    fn read(e: IUIAutomationElement, window: HWND) -> windows::core::Result<Self> {
        unsafe {
            let get = |p| e.GetCachedPropertyValueEx(p, true).ok();
            let role = e.CachedControlType()?;
            let password = e.CachedIsPassword().is_ok_and(|b| b.as_bool());
            Ok(Self {
                window,
                name: text(&e.CachedName().unwrap_or_default()),
                role,
                id: text(&e.CachedAutomationId().unwrap_or_default()),
                rect: e.CachedBoundingRectangle().unwrap_or_default(),
                enabled: e.CachedIsEnabled().is_ok_and(|b| b.as_bool()),
                offscreen: e.CachedIsOffscreen().is_ok_and(|b| b.as_bool()),
                password,
                value: get(UIA_ValueValuePropertyId).and_then(|v| BSTR::try_from(&v).ok()).map(|b| text(&b)).filter(|_| !password),
                on: get(UIA_ToggleToggleStatePropertyId).and_then(|v| i32::try_from(&v).ok()).map(|n| n == ToggleState_On.0),
                selected: get(UIA_SelectionItemIsSelectedPropertyId).and_then(|v| bool::try_from(&v).ok()).unwrap_or(false),
                e,
            })
        }
    }
    pub fn role_name(&self) -> &'static str {
        role_name(self.role)
    }
    /// One short line, as models read it.
    pub fn line(&self, reference: &str) -> String {
        let short = |s: &str| {
            let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
            if one.chars().count() > 100 { one.chars().take(100).collect::<String>() + "…" } else { one }
        };
        let mut l = format!("{reference} {} \"{}\"", self.role_name(), short(&self.name));
        if !self.id.is_empty() && self.id.len() < 40 && self.name.is_empty() {
            l += &format!(" id={}", self.id);
        }
        if let Some(v) = self.value.as_ref().filter(|v| !v.is_empty() && **v != self.name) {
            l += &format!(" value=\"{}\"", short(v));
        }
        match self.on {
            Some(true) => l += " on",
            Some(false) => l += " off",
            None => {}
        }
        if self.selected {
            l += " selected";
        }
        if self.password {
            l += " password";
        }
        if !self.enabled {
            l += " disabled";
        }
        l
    }
    fn pattern<T: Interface>(&self, id: UIA_PATTERN_ID) -> Option<T> {
        unsafe { self.e.GetCurrentPatternAs::<T>(id) }.ok()
    }
    pub fn middle(&self) -> Option<(i32, i32)> {
        let r = self.rect;
        if r.right <= r.left || r.bottom <= r.top {
            return None;
        }
        let mut p = POINT::default();
        // Programs know best where a part reacts, for example a link over two lines.
        if unsafe { self.e.GetClickablePoint(&mut p) }.is_ok_and(|b| b.as_bool()) && p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom {
            return Some((p.x, p.y));
        }
        Some((i32::midpoint(r.left, r.right), i32::midpoint(r.top, r.bottom)))
    }
    pub fn show(&self) {
        if let Some(p) = self.pattern::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId) {
            let _ = unsafe { p.ScrollIntoView() };
        }
    }
    pub fn focus(&self) -> bool {
        unsafe { self.e.SetFocus() }.is_ok()
    }
    pub fn focused(&self) -> bool {
        unsafe { self.e.CurrentHasKeyboardFocus() }.is_ok_and(|b| b.as_bool())
    }
    /// Newer text fields, such as the one of Notepad on Windows 11, look late at which letter a key event stands for.
    /// When several are waiting, all of them become the last one.
    pub fn late(&self) -> bool {
        let is = |s: windows::core::Result<BSTR>| text(&s.unwrap_or_default());
        unsafe { is(self.e.CurrentFrameworkId()) == "XAML" || is(self.e.CurrentClassName()).contains("RichEditD2D") }
    }
    /// Does what a click would, without the mouse.
    pub fn press(&self) -> Res {
        unsafe {
            if let Some(p) = self.pattern::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                return Ok(p.Invoke()?);
            }
            if let Some(p) = self.pattern::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
                return Ok(p.Select()?);
            }
            if let Some(p) = self.pattern::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
                return Ok(p.Toggle()?);
            }
            if let Some(p) = self.pattern::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId) {
                return Ok(p.Expand()?);
            }
            if let Some(p) = self.pattern::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId) {
                return Ok(p.DoDefaultAction()?);
            }
        }
        fail("failed", format!("\"{}\" cannot be seen, and the program offers no other way to use it.", self.name))
    }
    pub fn text(&self) -> Res<String> {
        if self.password {
            return fail("not_allowed", "Passwords are not read.");
        }
        unsafe {
            if let Some(p) = self.pattern::<IUIAutomationTextPattern>(UIA_TextPatternId)
                && let Ok(t) = p.DocumentRange().and_then(|r| r.GetText(50_000))
            {
                return Ok(text(&t).replace("\r\n", "\n").replace('\r', "\n"));
            }
            if let Some(p) = self.pattern::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                && let Ok(t) = p.CurrentValue()
            {
                return Ok(text(&t).replace("\r\n", "\n").replace('\r', "\n"));
            }
        }
        Ok(self.name.clone())
    }
    /// True when it worked, false when this part has no value that can be set.
    pub fn set_value(&self, v: &str) -> Res<bool> {
        unsafe {
            if let Some(p) = self.pattern::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                && p.CurrentIsReadOnly().is_ok_and(|r| !r.as_bool())
            {
                p.SetValue(&BSTR::from(v))?;
                return Ok(true);
            }
            if let (Some(p), Ok(n)) = (self.pattern::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId), v.trim().parse::<f64>()) {
                p.SetValue(n)?;
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub fn expand(&self, on: bool) -> bool {
        self.pattern::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
            .is_some_and(|p| unsafe { if on { p.Expand() } else { p.Collapse() } }.is_ok())
    }
    pub fn select(&self) -> bool {
        self.pattern::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).is_some_and(|p| unsafe { p.Select() }.is_ok())
    }
    pub fn toggle(&self, on: bool) -> Res {
        unsafe {
            if let Some(p) = self.pattern::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
                // Some boxes have a third state between the two.
                for _ in 0..3 {
                    let before = p.CurrentToggleState()?;
                    if (before == ToggleState_On) == on {
                        return Ok(());
                    }
                    p.Toggle()?;
                    // Some programs change it a moment later. Pressing again too early would undo it.
                    for _ in 0..50 {
                        if p.CurrentToggleState()? != before {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                }
                if (p.CurrentToggleState()? == ToggleState_On) == on {
                    return Ok(());
                }
                return fail("failed", format!("\"{}\" did not change.", self.name));
            }
            if let Some(p) = self.pattern::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
                if on {
                    p.Select()?;
                } else {
                    p.RemoveFromSelection()?;
                }
                return Ok(());
            }
        }
        if self.expand(on) {
            return Ok(());
        }
        fail("failed", format!("\"{}\" cannot be turned on or off.", self.name))
    }
}

/// Parts that were found before.
#[derive(Default)]
struct Known {
    refs: HashMap<u32, Element>,
    targets: HashMap<(isize, String), Element>,
}
static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);
pub static NEXT: AtomicU32 = AtomicU32::new(1);
pub fn forget() {
    *KNOWN.lock().unwrap() = Known::default();
}

/// One for each thread.
pub struct Uia {
    a: IUIAutomation,
    cache: IUIAutomationCacheRequest,
}

fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim()) || a.trim().to_lowercase() == b.trim().to_lowercase()
}

impl Uia {
    pub fn new() -> Res<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let a: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            // A program that hangs must not hold up a stop for long.
            if let Ok(a) = a.cast::<IUIAutomation2>() {
                let _ = a.SetConnectionTimeout(1500);
                let _ = a.SetTransactionTimeout(3000);
            }
            let cache = a.CreateCacheRequest()?;
            for p in [
                UIA_NamePropertyId,
                UIA_ControlTypePropertyId,
                UIA_AutomationIdPropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_IsPasswordPropertyId,
                UIA_ValueValuePropertyId,
                UIA_ToggleToggleStatePropertyId,
                UIA_SelectionItemIsSelectedPropertyId,
            ] {
                cache.AddProperty(p)?;
            }
            Ok(Self { a, cache })
        }
    }

    fn any(&self, mut all: Vec<IUIAutomationCondition>) -> Res<IUIAutomationCondition> {
        if all.len() == 1 {
            return Ok(all.remove(0));
        }
        let all: Vec<_> = all.into_iter().map(Some).collect();
        Ok(unsafe { self.a.CreateOrConditionFromNativeArray(&all) }?)
    }
    fn is(&self, p: UIA_PROPERTY_ID, v: VARIANT, f: PropertyConditionFlags) -> Res<IUIAutomationCondition> {
        Ok(unsafe { self.a.CreatePropertyConditionEx(p, &v, f) }?)
    }
    fn types(&self, t: &[UIA_CONTROLTYPE_ID]) -> Res<IUIAutomationCondition> {
        let all = t.iter().map(|t| self.is(UIA_ControlTypePropertyId, t.0.into(), PropertyConditionFlags_None)).collect::<Res<Vec<_>>>()?;
        self.any(all)
    }

    fn all(&self, w: HWND, c: &IUIAutomationCondition, limit: usize) -> Res<Vec<Element>> {
        unsafe {
            let root = self.a.ElementFromHandle(w)?;
            let found = root.FindAllBuildCache(TreeScope_Subtree, c, &self.cache)?;
            Ok((0..found.Length()?).take(limit).filter_map(|i| Element::read(found.GetElement(i).ok()?, w).ok()).collect())
        }
    }

    /// The window and what belongs to it: menus and lists that dropped down, dialogs, all of the same program.
    fn places(w: HWND) -> Vec<HWND> {
        let p = win::pid(w);
        let mut v = vec![w];
        v.extend(win::visible().into_iter().take_while(|x| *x != w).filter(|x| win::pid(x.to_owned()) == p));
        v
    }

    /// A part that is known already, if it is still there.
    fn fresh(&self, e: &Element) -> Option<Element> {
        let n = Element::read(unsafe { e.e.BuildUpdatedCache(&self.cache) }.ok()?, e.window).ok()?;
        (n.role == e.role && (e.name.is_empty() || n.name == e.name)).then_some(n)
    }

    /// Finds one part. The flag says that it was known already.
    pub fn find(&self, w: HWND, t: &Target) -> Res<Option<(Element, bool)>> {
        if let Some(r) = &t.reference {
            let n: u32 = r[1..].parse().unwrap_or(0);
            let Some(old) = KNOWN.lock().unwrap().refs.get(&n).cloned() else {
                return fail("stale", format!("{r} is not known. References come from computer_state and find."));
            };
            if let Some(e) = self.fresh(&old) {
                return Ok(Some((e, true)));
            }
            // The program may have built the same part again.
            if !win::exists(old.window) {
                return fail("stale", format!("{r} was in a window that is closed now."));
            }
            let again = Target {
                name: Some(old.name.clone()).filter(|n| !n.is_empty()),
                id: Some(old.id.clone()).filter(|n| !n.is_empty()),
                role: Some(old.role_name().into()),
                ..Target::default()
            };
            if again.name.is_none() && again.id.is_none() {
                return fail("stale", format!("{r} is not there any more. Look at the state again."));
            }
            let mut all = self.search(old.window, &again)?;
            all.retain(|e| e.name == old.name && e.role == old.role);
            if all.len() != 1 {
                return fail("stale", format!("{r} \"{}\" is not there any more. Look at the state again.", old.name));
            }
            let e = all.remove(0);
            KNOWN.lock().unwrap().refs.insert(n, e.clone());
            return Ok(Some((e, false)));
        }
        let key = (w.0 as isize, serde_json::to_string(t).unwrap_or_default());
        let known = KNOWN.lock().unwrap().targets.get(&key).cloned();
        if let Some(e) = known.and_then(|e| self.fresh(&e)).filter(|e| !e.offscreen) {
            return Ok(Some((e, true)));
        }
        let mut all = self.search(w, t)?;
        if all.is_empty() {
            return Ok(None);
        }
        let i = t.index.unwrap_or(0) as usize;
        if i >= all.len() {
            return Ok(None);
        }
        let e = all.swap_remove(i);
        let mut k = KNOWN.lock().unwrap();
        if k.targets.len() > 500 {
            k.targets.clear();
        }
        k.targets.insert(key, e.clone());
        Ok(Some((e, false)))
    }

    /// Parts that fit, the best ones first.
    fn search(&self, w: HWND, t: &Target) -> Res<Vec<Element>> {
        let mut c = vec![];
        if let Some(n) = &t.name {
            c.push(self.is(
                UIA_NamePropertyId,
                BSTR::from(n.trim()).into(),
                PropertyConditionFlags(PropertyConditionFlags_IgnoreCase.0 | PropertyConditionFlags_MatchSubstring.0),
            )?);
        }
        if let Some(r) = &t.role {
            c.push(self.types(&role_ids(r)?)?);
        }
        if let Some(id) = &t.id {
            c.push(self.is(UIA_AutomationIdPropertyId, BSTR::from(id.as_str()).into(), PropertyConditionFlags_None)?);
        }
        if c.is_empty() {
            return fail("invalid_request", "target needs a name, role, id or ref");
        }
        let c = if c.len() == 1 {
            c.remove(0)
        } else {
            let c: Vec<_> = c.into_iter().map(Some).collect();
            unsafe { self.a.CreateAndConditionFromNativeArray(&c) }?
        };
        let mut found = vec![];
        let mut error = None;
        for w in Self::places(w) {
            match self.all(w, &c, 2000) {
                Ok(v) => found.extend(v),
                Err(e) => error = Some(e),
            }
        }
        if found.is_empty()
            && let Some(e) = error
        {
            return Err(Fail { code: "failed", message: format!("The program does not show its parts now. {}", e.message) });
        }
        // A shortcut behind the name of a menu entry does not count, and neither does the letter mark.
        let plain = |n: &str| n.split('\t').next().unwrap_or(n).trim_end_matches(['…', '.', ':']).to_string();
        let exact = |e: &Element| t.name.as_ref().is_none_or(|n| same(&plain(&e.name), &plain(n)));
        if found.iter().any(|e| exact(e) && (!e.offscreen || t.index.is_some())) {
            found.retain(&exact);
        }
        if t.index.is_none() {
            // Labels often have the name of the field beside them, and windows that of their button.
            let passive = |e: &Element| t.role.is_none() && (!USEFUL.contains(&e.role) || e.role == UIA_TextControlTypeId);
            found.sort_by_key(|e| (e.offscreen, !e.enabled, passive(e), e.name.len()));
        }
        Ok(found)
    }

    /// Gives a part a number that later requests can use.
    pub fn number(e: &Element) -> String {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut k = KNOWN.lock().unwrap();
        // Old numbers are forgotten.
        if k.refs.len() > 3000 {
            k.refs.retain(|x, _| x + 1500 > n);
        }
        k.refs.insert(n, e.clone());
        format!("e{n}")
    }

    /// The useful parts of a window, as lines.
    pub fn outline(&self, w: HWND, filter: Option<&str>, limit: usize) -> Res<(Vec<String>, usize)> {
        let on = self.is(UIA_IsOffscreenPropertyId, false.into(), PropertyConditionFlags_None)?;
        let c = unsafe { self.a.CreateAndCondition(&on, &self.types(&USEFUL)?) }?;
        let mut all: Vec<Element> = vec![];
        for w in Self::places(w) {
            all.extend(self.all(w, &c, 5000)?);
        }
        let has = |s: &str, f: &str| s.to_lowercase().contains(&f.to_lowercase());
        all.retain(|e| {
            let named = !e.name.trim().is_empty() || e.value.as_ref().is_some_and(|v| !v.is_empty());
            (named || ![UIA_TextControlTypeId, UIA_DataItemControlTypeId, UIA_ListItemControlTypeId].contains(&e.role))
                && filter.is_none_or(|f| has(&e.name, f) || e.value.as_ref().is_some_and(|v| has(v, f)) || has(&e.id, f))
        });
        // The text inside a button says the same as the button.
        let mut last = String::new();
        all.retain(|e| {
            let repeats = e.role == UIA_TextControlTypeId && e.name == last;
            last.clone_from(&e.name);
            !repeats
        });
        let n = all.len();
        Ok((all.iter().take(limit).map(|e| e.line(&Self::number(e))).collect(), n))
    }

    pub fn focused(&self) -> Option<Element> {
        let e = unsafe { self.a.GetFocusedElementBuildCache(&self.cache) }.ok()?;
        Element::read(e, win::front()?).ok()
    }
}
