//! What a screen reader is told. The window keeps a list of what the last frame showed, in
//! reading order, and UI Automation asks about it through the objects here. Until somebody asks,
//! none of this exists.
//!
//! All calls arrive on the window's own thread. What they ask for is noted and done by the window
//! afterwards, because it may be in the middle of something.
#![allow(non_upper_case_globals)] // The interface's own names.

use std::cell::RefCell;
use std::rc::Rc;

use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, PostMessageW};
use windows::core::{BOOL, BSTR, Error, HRESULT, IUnknown, Interface, PCWSTR, Result, implement};

use crate::cx::WM_WAKE;
use crate::el::Role;
use crate::geometry::Rect;
use crate::layout::mix;
use crate::paint::{Hit, Memory, POPUP, Words};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    Text,
    Button,
    Check(bool),
    Radio(bool),
    Tab(bool),
    /// A closed or open list of choices.
    Combo(bool),
    Choice(bool),
    Edit {
        read_only: bool,
    },
}

/// One thing on screen.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Node {
    pub id: u64,
    pub kind: Kind,
    pub name: String,
    /// The text in an input, or the choice made.
    pub value: String,
    /// The tooltip.
    pub help: String,
    /// In pixels of the window.
    pub rect: Rect,
    pub visible: bool,
    pub enabled: bool,
    pub focusable: bool,
    /// Read out when it changes, wherever the reader is.
    pub live: bool,
}

/// What a screen reader wants done.
pub(crate) enum Request {
    Press(u64),
    Focus(u64),
    Write(u64, String),
}

/// What a frame showed, as far as it can be reached: behind a dialog nothing can.
pub(crate) fn nodes<S>(hits: &[Hit<S>], words: &[Words], memory: &Memory, scale: f32) -> Vec<Node> {
    let from = hits.iter().rposition(|h| h.blocks).unwrap_or(0);
    let choices = memory.open.map(|open| (open, mix(open, POPUP)));
    let mut words = words.iter().skip_while(|w| from > 0 && w.after <= from).peekable();
    let mut nodes = Vec::with_capacity(hits.len() - from);
    let pixels = |r: Rect| Rect::new(r.x * scale, r.y * scale, r.w * scale, r.h * scale);
    let place = |rect: Rect, clip: Rect| {
        let seen = rect.intersect(&clip);
        if seen.is_empty() { (pixels(rect), false) } else { (pixels(seen), true) }
    };
    for i in from..=hits.len() {
        while let Some(w) = words.next_if(|w| w.after <= i) {
            let (rect, visible) = place(w.rect, w.clip);
            nodes.push(Node {
                id: w.id,
                kind: Kind::Text,
                name: w.text.clone(),
                value: String::new(),
                help: String::new(),
                rect,
                visible,
                enabled: true,
                focusable: false,
                live: w.live,
            });
        }
        let Some(h) = hits.get(i).filter(|h| h.id != POPUP) else { continue };
        let choice = choices.filter(|(_, list)| h.parent.is_some_and(|p| hits[p].id == *list)).map(|(open, list)| {
            let popup = hits.iter().find(|h| h.id == open).and_then(|h| h.popup.as_ref());
            popup.and_then(|p| p.selected).is_some_and(|s| h.id == mix(list, s as u64))
        });
        let kind = match (&h.edit, &h.popup, choice, h.role) {
            (Some(edit), ..) => Kind::Edit { read_only: edit.change.is_none() },
            (_, Some(_), ..) => Kind::Combo(memory.open == Some(h.id)),
            _ if h.click.is_none() => continue,
            (_, _, Some(chosen), _) => Kind::Choice(chosen),
            (.., Role::Button) => Kind::Button,
            (.., Role::Check(on)) => Kind::Check(on),
            (.., Role::Radio(on)) => Kind::Radio(on),
            (.., Role::Tab(on)) => Kind::Tab(on),
        };
        let chosen = h.popup.as_ref().and_then(|p| p.items.get(p.selected?));
        let value = h.edit.as_ref().map(|e| &e.text).or(chosen).cloned().unwrap_or_default();
        let (rect, visible) = place(h.rect, h.clip);
        nodes.push(Node {
            id: h.id,
            kind,
            name: h.label.clone(),
            value,
            help: h.tip.clone().unwrap_or_default(),
            rect,
            visible,
            enabled: h.enabled,
            focusable: h.focusable(),
            live: false,
        });
    }
    nodes
}

#[derive(Default)]
pub(crate) struct Tree {
    hwnd: HWND,
    title: &'static str,
    nodes: Vec<Node>,
    focus: Option<u64>,
    requests: Vec<Request>,
}

type Shared = Rc<RefCell<Tree>>;

pub(crate) struct Access(Shared);

impl Access {
    pub fn new(hwnd: HWND, title: &'static str) -> Self {
        Self(Rc::new(RefCell::new(Tree { hwnd, title, ..Default::default() })))
    }

    /// The answer to `WM_GETOBJECT`.
    pub fn answer(&self, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let root: IRawElementProviderSimple = Root(self.0.clone()).into();
        unsafe { UiaReturnRawElementProvider(self.0.borrow().hwnd, wp, lp, &root) }
    }

    pub fn requests(&self) -> Vec<Request> {
        std::mem::take(&mut self.0.borrow_mut().requests)
    }

    /// Takes over what a frame showed and tells whoever listens what is different.
    pub fn update(&self, nodes: Vec<Node>, focus: Option<u64>) {
        let (old, was) = {
            let mut tree = self.0.borrow_mut();
            let old = std::mem::replace(&mut tree.nodes, nodes);
            (old, std::mem::replace(&mut tree.focus, focus))
        };
        if !unsafe { UiaClientsAreListening() }.as_bool() {
            return;
        }
        let tree = self.0.borrow();
        let same = tree.nodes.len() == old.len() && tree.nodes.iter().zip(&old).all(|(a, b)| a.id == b.id);
        // Nothing may be borrowed while events go out: listeners ask back at once.
        let mut news = Vec::new();
        for node in tree.nodes.iter().filter(|n| n.live || Some(n.id) == focus) {
            let Some(before) = old.iter().find(|o| o.id == node.id) else { continue };
            if node.live && node.name != before.name {
                news.push(News::Live(node.id));
            } else if node.kind != before.kind || node.value != before.value {
                news.push(News::Changed(before.clone(), node.clone()));
            }
        }
        drop(tree);
        unsafe {
            if !same {
                let root: IRawElementProviderSimple = Root(self.0.clone()).into();
                let _ = UiaRaiseStructureChangedEvent(
                    &root,
                    StructureChangeType_ChildrenInvalidated,
                    std::ptr::null_mut(),
                    0,
                );
            }
            for n in news {
                match n {
                    News::Live(id) => {
                        let _ = UiaRaiseAutomationEvent(&self.element(id), UIA_LiveRegionChangedEventId);
                    }
                    News::Changed(before, now) => {
                        let element = self.element(now.id);
                        if let Some(property) = changing(now.kind) {
                            let (a, b) = (value_of(&before, property), value_of(&now, property));
                            let _ = UiaRaiseAutomationPropertyChangedEvent(&element, property, &a, &b);
                        }
                    }
                }
            }
            if let Some(id) = focus.filter(|_| was != focus) {
                let _ = UiaRaiseAutomationEvent(&self.element(id), UIA_AutomationFocusChangedEventId);
            }
        }
    }

    fn element(&self, id: u64) -> IRawElementProviderSimple {
        Element { tree: self.0.clone(), id }.into()
    }
}

enum News {
    Live(u64),
    Changed(Node, Node),
}

/// The property that says what the user just did to a control.
fn changing(kind: Kind) -> Option<UIA_PROPERTY_ID> {
    Some(match kind {
        Kind::Check(_) => UIA_ToggleToggleStatePropertyId,
        Kind::Radio(_) | Kind::Tab(_) | Kind::Choice(_) => UIA_SelectionItemIsSelectedPropertyId,
        Kind::Combo(_) | Kind::Edit { .. } => UIA_ValueValuePropertyId,
        Kind::Text | Kind::Button => return None,
    })
}

fn value_of(node: &Node, property: UIA_PROPERTY_ID) -> VARIANT {
    match (node.kind, property) {
        (Kind::Check(on), UIA_ToggleToggleStatePropertyId) => VARIANT::from(toggle_state(on).0),
        (Kind::Radio(on) | Kind::Tab(on) | Kind::Choice(on), _) => VARIANT::from(on),
        _ => VARIANT::from(node.value.as_str()),
    }
}

fn toggle_state(on: bool) -> ToggleState {
    if on { ToggleState_On } else { ToggleState_Off }
}

impl Tree {
    fn node(&self, id: u64) -> Result<&Node> {
        self.nodes.iter().find(|n| n.id == id).ok_or_else(gone)
    }

    fn ask(&mut self, request: Request) -> Result<()> {
        self.requests.push(request);
        unsafe { PostMessageW(Some(self.hwnd), WM_WAKE, WPARAM(0), LPARAM(0)) }
    }

    /// From pixels of the window to pixels of the screen.
    fn on_screen(&self, r: Rect) -> UiaRect {
        let mut p = POINT::default();
        let _ = unsafe { ClientToScreen(self.hwnd, &mut p) };
        UiaRect {
            left: f64::from(p.x) + f64::from(r.x),
            top: f64::from(p.y) + f64::from(r.y),
            width: r.w.into(),
            height: r.h.into(),
        }
    }
}

fn gone() -> Error {
    HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into()
}

fn fragment(tree: &Shared, id: Option<u64>) -> Result<IRawElementProviderFragment> {
    // An empty error is a success that found nothing.
    id.map(|id| Element { tree: tree.clone(), id }.into()).ok_or_else(Error::empty)
}

const OPTIONS: ProviderOptions =
    ProviderOptions(ProviderOptions_ServerSideProvider.0 | ProviderOptions_UseComThreading.0);

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot)]
struct Root(Shared);

impl IRawElementProviderSimple_Impl for Root_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(OPTIONS)
    }

    fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> Result<IUnknown> {
        Err(Error::empty())
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(match property {
            UIA_ControlTypePropertyId => VARIANT::from(UIA_WindowControlTypeId.0),
            UIA_NamePropertyId => VARIANT::from(self.0.borrow().title),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(self.0.borrow().hwnd) }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let id = {
            let tree = self.0.borrow();
            match direction {
                NavigateDirection_FirstChild => tree.nodes.first().map(|n| n.id),
                NavigateDirection_LastChild => tree.nodes.last().map(|n| n.id),
                _ => None,
            }
        };
        fragment(&self.0, id)
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        // The window itself supplies it.
        Ok(std::ptr::null_mut())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let tree = self.0.borrow();
        let mut r = RECT::default();
        unsafe { GetClientRect(tree.hwnd, &mut r)? };
        Ok(tree.on_screen(Rect::new(0.0, 0.0, r.right as f32, r.bottom as f32)))
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Root(self.0.clone()).into())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let id = {
            let tree = self.0.borrow();
            let mut p = POINT { x: x as i32, y: y as i32 };
            let _ = unsafe { ScreenToClient(tree.hwnd, &mut p) };
            let mut there = tree.nodes.iter().rev().filter(|n| n.visible);
            there.find(|n| n.rect.contains(p.x as f32, p.y as f32)).map(|n| n.id)
        };
        fragment(&self.0, id)
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let id = {
            let tree = self.0.borrow();
            tree.focus.filter(|id| tree.node(*id).is_ok())
        };
        fragment(&self.0, id)
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider,
    IToggleProvider,
    ISelectionItemProvider,
    IExpandCollapseProvider,
    IValueProvider
)]
struct Element {
    tree: Shared,
    id: u64,
}

impl Element {
    fn get<T>(&self, what: impl FnOnce(&Node) -> T) -> Result<T> {
        self.tree.borrow().node(self.id).map(what)
    }

    fn press(&self) -> Result<()> {
        if !self.get(|n| n.enabled)? {
            return Err(HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
        }
        self.tree.borrow_mut().ask(Request::Press(self.id))
    }
}

impl IRawElementProviderSimple_Impl for Element_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(OPTIONS)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let kind = self.get(|n| n.kind)?;
        let own: IRawElementProviderSimple = Element { tree: self.tree.clone(), id: self.id }.into();
        match (pattern, kind) {
            (UIA_InvokePatternId, Kind::Button | Kind::Choice(_)) => own.cast::<IInvokeProvider>()?.cast(),
            (UIA_TogglePatternId, Kind::Check(_)) => own.cast::<IToggleProvider>()?.cast(),
            (UIA_SelectionItemPatternId, Kind::Radio(_) | Kind::Tab(_) | Kind::Choice(_)) => {
                own.cast::<ISelectionItemProvider>()?.cast()
            }
            (UIA_ExpandCollapsePatternId, Kind::Combo(_)) => own.cast::<IExpandCollapseProvider>()?.cast(),
            (UIA_ValuePatternId, Kind::Combo(_) | Kind::Edit { .. }) => own.cast::<IValueProvider>()?.cast(),
            _ => Err(Error::empty()),
        }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let tree = self.tree.borrow();
        let n = tree.node(self.id)?;
        Ok(match property {
            UIA_ControlTypePropertyId => {
                let control = match n.kind {
                    Kind::Text => UIA_TextControlTypeId,
                    Kind::Button => UIA_ButtonControlTypeId,
                    Kind::Check(_) => UIA_CheckBoxControlTypeId,
                    Kind::Radio(_) => UIA_RadioButtonControlTypeId,
                    Kind::Tab(_) => UIA_TabItemControlTypeId,
                    Kind::Combo(_) => UIA_ComboBoxControlTypeId,
                    Kind::Choice(_) => UIA_ListItemControlTypeId,
                    Kind::Edit { .. } => UIA_EditControlTypeId,
                };
                VARIANT::from(control.0)
            }
            UIA_NamePropertyId => VARIANT::from(n.name.as_str()),
            UIA_HelpTextPropertyId => VARIANT::from(n.help.as_str()),
            UIA_IsEnabledPropertyId => VARIANT::from(n.enabled),
            UIA_IsOffscreenPropertyId => VARIANT::from(!n.visible),
            UIA_IsKeyboardFocusablePropertyId => VARIANT::from(n.focusable),
            UIA_HasKeyboardFocusPropertyId => {
                VARIANT::from(tree.focus == Some(n.id) && unsafe { GetFocus() } == tree.hwnd)
            }
            // Text says something; everything else here also does something.
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => VARIANT::from(true),
            UIA_LiveSettingPropertyId if n.live => VARIANT::from(Polite.0),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        Err(Error::empty())
    }
}

impl IRawElementProviderFragment_Impl for Element_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        if direction == NavigateDirection_Parent {
            return Ok(Root(self.tree.clone()).into());
        }
        let id = {
            let tree = self.tree.borrow();
            let at = tree.nodes.iter().position(|n| n.id == self.id).ok_or_else(gone)?;
            let to = match direction {
                NavigateDirection_NextSibling => tree.nodes.get(at + 1),
                NavigateDirection_PreviousSibling => at.checked_sub(1).and_then(|i| tree.nodes.get(i)),
                _ => None,
            };
            to.map(|n| n.id)
        };
        fragment(&self.tree, id)
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let parts = [UiaAppendRuntimeId as i32, self.id as i32, (self.id >> 32) as i32];
        unsafe {
            let array = SafeArrayCreateVector(VT_I4, 0, parts.len() as u32);
            if array.is_null() {
                return Err(E_FAIL.into());
            }
            for (i, part) in parts.iter().enumerate() {
                SafeArrayPutElement(array, &(i as i32), (&raw const *part).cast())?;
            }
            Ok(array)
        }
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let tree = self.tree.borrow();
        Ok(tree.on_screen(tree.node(self.id)?.rect))
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        self.tree.borrow_mut().ask(Request::Focus(self.id))
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Root(self.tree.clone()).into())
    }
}

impl IInvokeProvider_Impl for Element_Impl {
    fn Invoke(&self) -> Result<()> {
        self.press()
    }
}

impl IToggleProvider_Impl for Element_Impl {
    fn Toggle(&self) -> Result<()> {
        self.press()
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        self.get(|n| toggle_state(n.kind == Kind::Check(true)))
    }
}

impl ISelectionItemProvider_Impl for Element_Impl {
    fn Select(&self) -> Result<()> {
        self.press()
    }

    fn AddToSelection(&self) -> Result<()> {
        self.press()
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Err(HRESULT(UIA_E_INVALIDOPERATION as i32).into())
    }

    fn IsSelected(&self) -> Result<BOOL> {
        self.get(|n| matches!(n.kind, Kind::Radio(true) | Kind::Tab(true) | Kind::Choice(true)).into())
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        Ok(Root(self.tree.clone()).into())
    }
}

impl IExpandCollapseProvider_Impl for Element_Impl {
    fn Expand(&self) -> Result<()> {
        if self.get(|n| n.kind)? == Kind::Combo(false) { self.press() } else { Ok(()) }
    }

    fn Collapse(&self) -> Result<()> {
        if self.get(|n| n.kind)? == Kind::Combo(true) { self.press() } else { Ok(()) }
    }

    fn ExpandCollapseState(&self) -> Result<ExpandCollapseState> {
        let open = self.get(|n| n.kind)? == Kind::Combo(true);
        Ok(if open { ExpandCollapseState_Expanded } else { ExpandCollapseState_Collapsed })
    }
}

impl IValueProvider_Impl for Element_Impl {
    fn SetValue(&self, value: &PCWSTR) -> Result<()> {
        if self.IsReadOnly()?.as_bool() {
            return Err(HRESULT(UIA_E_INVALIDOPERATION as i32).into());
        }
        let text = unsafe { value.to_string() }.map_err(|_| Error::from(E_FAIL))?;
        self.tree.borrow_mut().ask(Request::Write(self.id, text))
    }

    fn Value(&self) -> Result<BSTR> {
        self.get(|n| BSTR::from(n.value.as_str()))
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        self.get(|n| (n.kind != Kind::Edit { read_only: false } || !n.enabled).into())
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::WindowsAndMessaging::WM_CLOSE;

    use super::*;
    use crate::window::{WindowOptions, open, run_until_closed};
    use crate::*;

    #[derive(Default)]
    struct State {
        on: bool,
        pressed: usize,
        typed: String,
        picked: usize,
        dialog: bool,
    }

    fn view(s: &State, _: Viewport) -> El<'_, State> {
        use crate::theme::*;
        let page = col()
            .child(title("Heading"))
            .child(button("Go").tip("Goes").on_click(|s: &mut State, _| s.pressed += 1))
            .child(button("Not now").enabled(false).on_click(|_, _| {}))
            .child(check("Switch", s.on).on_click(|s: &mut State, _| s.on = !s.on))
            .child(input("in", &s.typed, "Type here", |s: &mut State, _, text| s.typed = text))
            .child(combo("One").label("Number").choices(
                vec!["One".into(), "Two".into()],
                Some(s.picked),
                |s: &mut State, _, i| s.picked = i,
            ))
            .child(text(format!("{} pressed", s.pressed)).live());
        let ask =
            || dialog(col().child(text("Really?")).child(button("Yes").on_click(|s: &mut State, _| s.dialog = false)));
        stack().child(page).when(s.dialog, ask)
    }

    /// Asks the way a screen reader does, from another thread and through the system.
    fn read(window: isize) -> Result<()> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let uia: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            // It would wait two seconds each time for a window that is never shown to come forward.
            uia.SetAutoSetFocus(false)?;
            let window = HWND(window as _);
            let root = uia.ElementFromHandle(window)?;
            assert_eq!(root.CurrentName()?, "A test");
            let all = || -> Result<Vec<IUIAutomationElement>> {
                let found = root.FindAll(TreeScope_Children, &uia.ControlViewCondition()?)?;
                // The frame of the window comes with a title bar of its own.
                let own = (0..found.Length()?).map(|i| found.GetElement(i));
                own.filter(|e| e.as_ref().is_ok_and(|e| e.CurrentControlType() != Ok(UIA_TitleBarControlTypeId)))
                    .collect()
            };
            // What was asked for is done a moment later.
            let find = |name: &str| -> Result<IUIAutomationElement> {
                for _ in 0..200 {
                    if let Some(e) = all()?.into_iter().find(|e| e.CurrentName().is_ok_and(|n| n == name)) {
                        return Ok(e);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                panic!("no {name}")
            };
            let soon = |what: &dyn Fn() -> bool| {
                (0..200).any(|_| {
                    what() || {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                        false
                    }
                })
            };
            let names: Vec<String> = all()?.iter().map(|e| e.CurrentName().unwrap().to_string()).collect();
            assert_eq!(names, ["Heading", "Go", "Not now", "Switch", "Type here", "Number", "0 pressed"]);

            let go = find("Go")?;
            assert_eq!(go.CurrentControlType()?, UIA_ButtonControlTypeId);
            assert_eq!(go.CurrentHelpText()?, "Goes");
            assert!(go.CurrentBoundingRectangle()?.right > 0);
            go.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke()?;
            find("1 pressed")?;
            assert!(!find("Not now")?.CurrentIsEnabled()?.as_bool());

            let switch = find("Switch")?.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)?;
            assert_eq!(switch.CurrentToggleState()?, ToggleState_Off);
            switch.Toggle()?;
            assert!(soon(&|| switch.CurrentToggleState() == Ok(ToggleState_On)));

            let field = find("Type here")?.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)?;
            field.SetValue(&BSTR::from("hello"))?;
            assert!(soon(&|| field.CurrentValue().is_ok_and(|v| v == "hello")));

            let number = find("Number")?;
            let open = number.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)?;
            open.Expand()?;
            assert!(soon(&|| all().is_ok_and(|a| a.len() == 2)), "only the open list can be reached");
            find("Two")?
                .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)?
                .Select()?;
            let value = find("Number")?.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)?;
            assert_eq!(value.CurrentValue()?, "Two");
            PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0))
        }
    }

    #[test]
    fn a_screen_reader_reads_and_works_the_window() {
        let options = WindowOptions {
            title: "A test",
            size: (400.0, 400.0),
            min_size: (100.0, 100.0),
            maximised: false,
            view,
            start: |_, _| {},
            escape: |_, _| {},
        };
        // Never shown: nobody at the PC notices.
        let (window, hwnd) = open(State::default(), options).unwrap();
        let hwnd = hwnd.0 as isize;
        let reader = std::thread::spawn(move || {
            let result = std::panic::catch_unwind(|| read(hwnd));
            let _ = unsafe { PostMessageW(Some(HWND(hwnd as _)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            result
        });
        let state = run_until_closed(window);
        reader.join().unwrap().unwrap().unwrap();
        assert_eq!((state.pressed, state.on, state.typed.as_str(), state.picked), (1, true, "hello", 1));
    }

    #[test]
    fn behind_a_dialog_nothing_is_read() {
        let hit = |id, blocks| {
            let mut h = Hit::<()>::new(id, Rect::new(0.0, 0.0, 10.0, 10.0), Rect::new(0.0, 0.0, 10.0, 10.0), None);
            h.blocks = blocks;
            h.click = Some(Rc::new(|_, _| {}));
            h
        };
        let hits = [hit(1, false), hit(2, true), hit(3, false)];
        let area = Rect::new(0.0, 0.0, 5.0, 5.0);
        let words = |id, after| Words { id, text: "x".into(), rect: area, clip: area, live: false, after };
        let words = [words(10, 0), words(11, 1), words(12, 2), words(13, 3)];
        let ids: Vec<u64> = nodes(&hits, &words, &Memory::default(), 2.0).iter().map(|n| n.id).collect();
        assert_eq!(ids, [2, 12, 3, 13]);
    }
}
