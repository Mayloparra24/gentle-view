//! UI Automation for the Windows backend: the accessibility tree behind
//! `gentle-view tree` and `gentle-view find`, and the Invoke pattern behind
//! `gentle-view invoke`.
//!
//! An app built with AccessKit (zed#56065 gave GPUI one) exposes a real UI
//! Automation tree; an app that annotates nothing exposes whatever the Win32
//! proxy and its own provider give, which for a bare window is often only panes
//! and a few controls. This module reads what the app exposes and never asks the
//! app to cooperate, exactly like the rest of the tool.
//!
//! Every number here is a physical pixel: the bounds UI Automation reports are
//! screen coordinates, and they are moved to the client area, so a node's
//! rectangle is the same pixel rectangle a `screenshot` of that window shows and
//! a `click` accepts.
//!
//! UI Automation is COM, and COM is initialized per thread. The MCP server runs
//! a tool on a tokio worker thread, so every entry point initializes COM for the
//! thread it lands on and uninitializes it again before returning, unless the
//! thread already had it.

use std::collections::HashMap;

use windows::Win32::Foundation::{HWND, POINT, RPC_E_CHANGED_MODE};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationTreeWalker, IUIAutomationValuePattern, UIA_AppBarControlTypeId,
    UIA_ButtonControlTypeId, UIA_CONTROLTYPE_ID, UIA_CalendarControlTypeId,
    UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId, UIA_CustomControlTypeId,
    UIA_DataGridControlTypeId, UIA_DataItemControlTypeId, UIA_DocumentControlTypeId,
    UIA_EditControlTypeId, UIA_GroupControlTypeId, UIA_HeaderControlTypeId,
    UIA_HeaderItemControlTypeId, UIA_HyperlinkControlTypeId, UIA_ImageControlTypeId,
    UIA_InvokePatternId, UIA_ListControlTypeId, UIA_ListItemControlTypeId,
    UIA_MenuBarControlTypeId, UIA_MenuControlTypeId, UIA_MenuItemControlTypeId,
    UIA_PaneControlTypeId, UIA_ProgressBarControlTypeId, UIA_RadioButtonControlTypeId,
    UIA_ScrollBarControlTypeId, UIA_SemanticZoomControlTypeId, UIA_SeparatorControlTypeId,
    UIA_SliderControlTypeId, UIA_SpinnerControlTypeId, UIA_SplitButtonControlTypeId,
    UIA_StatusBarControlTypeId, UIA_TabControlTypeId, UIA_TabItemControlTypeId,
    UIA_TableControlTypeId, UIA_TextControlTypeId, UIA_ThumbControlTypeId,
    UIA_TitleBarControlTypeId, UIA_ToolBarControlTypeId, UIA_ToolTipControlTypeId,
    UIA_TreeControlTypeId, UIA_TreeItemControlTypeId, UIA_ValuePatternId, UIA_WindowControlTypeId,
};
use windows::core::{BSTR, IUnknown, Interface};

use super::windows::{existing, to_hwnd};
use super::{AccessibilityNode, AccessibilityTree, Error, Rect, Result, TreeRequest, WindowHandle};
use crate::select;

/// The control type names of UI Automation, as the tree reports them.
///
/// UI Automation also offers a *localized* control type name, which changes with
/// the display language of the machine; the tree reports this stable name
/// instead, so a selector written once works on every machine.
const CONTROL_TYPES: [(UIA_CONTROLTYPE_ID, &str); 41] = [
    (UIA_AppBarControlTypeId, "AppBar"),
    (UIA_ButtonControlTypeId, "Button"),
    (UIA_CalendarControlTypeId, "Calendar"),
    (UIA_CheckBoxControlTypeId, "CheckBox"),
    (UIA_ComboBoxControlTypeId, "ComboBox"),
    (UIA_CustomControlTypeId, "Custom"),
    (UIA_DataGridControlTypeId, "DataGrid"),
    (UIA_DataItemControlTypeId, "DataItem"),
    (UIA_DocumentControlTypeId, "Document"),
    (UIA_EditControlTypeId, "Edit"),
    (UIA_GroupControlTypeId, "Group"),
    (UIA_HeaderControlTypeId, "Header"),
    (UIA_HeaderItemControlTypeId, "HeaderItem"),
    (UIA_HyperlinkControlTypeId, "Hyperlink"),
    (UIA_ImageControlTypeId, "Image"),
    (UIA_ListControlTypeId, "List"),
    (UIA_ListItemControlTypeId, "ListItem"),
    (UIA_MenuControlTypeId, "Menu"),
    (UIA_MenuBarControlTypeId, "MenuBar"),
    (UIA_MenuItemControlTypeId, "MenuItem"),
    (UIA_PaneControlTypeId, "Pane"),
    (UIA_ProgressBarControlTypeId, "ProgressBar"),
    (UIA_RadioButtonControlTypeId, "RadioButton"),
    (UIA_ScrollBarControlTypeId, "ScrollBar"),
    (UIA_SemanticZoomControlTypeId, "SemanticZoom"),
    (UIA_SeparatorControlTypeId, "Separator"),
    (UIA_SliderControlTypeId, "Slider"),
    (UIA_SpinnerControlTypeId, "Spinner"),
    (UIA_SplitButtonControlTypeId, "SplitButton"),
    (UIA_StatusBarControlTypeId, "StatusBar"),
    (UIA_TabControlTypeId, "Tab"),
    (UIA_TabItemControlTypeId, "TabItem"),
    (UIA_TableControlTypeId, "Table"),
    (UIA_TextControlTypeId, "Text"),
    (UIA_ThumbControlTypeId, "Thumb"),
    (UIA_TitleBarControlTypeId, "TitleBar"),
    (UIA_ToolBarControlTypeId, "ToolBar"),
    (UIA_ToolTipControlTypeId, "ToolTip"),
    (UIA_TreeControlTypeId, "Tree"),
    (UIA_TreeItemControlTypeId, "TreeItem"),
    (UIA_WindowControlTypeId, "Window"),
];

/// COM initialized for the thread this call runs on.
///
/// UI Automation needs COM on the calling thread, and a thread that already owns
/// an apartment of its own (the main thread of a test, for example) must keep
/// it: this guard only uninitializes what it initialized itself.
struct Apartment {
    /// Whether this call initialized COM and may uninitialize it again.
    owned: bool,
}

impl Apartment {
    /// Initialize COM on this thread, or accept the apartment it already has.
    fn enter() -> Result<Self> {
        // SAFETY: `CoInitializeEx` takes no pointer that has to outlive it.
        let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if initialized.is_ok() {
            return Ok(Self { owned: true });
        }
        if initialized == RPC_E_CHANGED_MODE {
            // The thread already has an apartment with another threading model,
            // which UI Automation works with too; uninitializing it would break
            // whatever else on the thread owns it.
            return Ok(Self { owned: false });
        }
        Err(Error::Failed(format!(
            "cannot initialize COM for the accessibility tree: {}",
            initialized.message()
        )))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.owned {
            // SAFETY: this call is the one that initialized the apartment.
            unsafe { CoUninitialize() };
        }
    }
}

/// A UI Automation client for this thread.
fn automation() -> Result<IUIAutomation> {
    // SAFETY: COM is initialized on this thread by the `Apartment` the caller
    // holds, and the created client releases itself when it drops.
    unsafe { CoCreateInstance(&CUIAutomation, None::<&IUnknown>, CLSCTX_INPROC_SERVER) }
        .map_err(|error| Error::Failed(format!("cannot start UI Automation: {error}")))
}

/// Read the accessibility tree of the window `request` names.
pub(super) fn tree(request: &TreeRequest) -> Result<AccessibilityTree> {
    let _apartment = Apartment::enter()?;
    read_tree(request, None)
}

fn read_tree(
    request: &TreeRequest,
    retained: Option<&mut HashMap<Vec<usize>, IUIAutomationElement>>,
) -> Result<AccessibilityTree> {
    if request.max_nodes == 0 {
        return Err(Error::Failed(
            "max nodes must be one or more: the tree always holds the window element".to_string(),
        ));
    }
    let hwnd = to_hwnd(request.window);
    let handle = request.window.0;
    existing(hwnd, handle)?;
    let origin = client_origin(hwnd, handle)?;

    let automation = automation()?;
    // SAFETY: COM is initialized on this thread, and both interfaces belong to
    // it until they drop at the end of this function.
    let (walker, element) = unsafe {
        (
            automation.ControlViewWalker(),
            automation.ElementFromHandle(hwnd),
        )
    };
    let walker = walker.map_err(|error| failed(handle, error))?;
    let element = element.map_err(|error| failed(handle, error))?;

    let mut budget = Budget {
        left: request.max_nodes,
        nodes: 0,
        truncated: false,
        retained,
        path: Vec::new(),
    };
    let root = read_element(&element, 0, request.depth, &mut budget, origin, &walker)?;
    Ok(AccessibilityTree {
        root,
        nodes: budget.nodes,
        truncated: budget.truncated,
    })
}

/// The limits and optional invoke targets for this walk.
struct Budget<'a> {
    retained: Option<&'a mut HashMap<Vec<usize>, IUIAutomationElement>>,
    path: Vec<usize>,
    /// Elements this read may still take.
    left: usize,
    /// Elements this read took.
    nodes: usize,
    /// Whether a limit left an element of the tree unread.
    truncated: bool,
}

/// One element and, while the limits allow, the elements it contains.
fn read_element(
    element: &IUIAutomationElement,
    level: u32,
    depth: u32,
    budget: &mut Budget<'_>,
    origin: POINT,
    walker: &IUIAutomationTreeWalker,
) -> Result<AccessibilityNode> {
    budget.nodes += 1;
    budget.left -= 1;
    if let Some(retained) = &mut budget.retained {
        retained.insert(budget.path.clone(), element.clone());
    }

    // SAFETY: every call only reads a property of the element UI Automation
    // handed this function, and a provider that refuses one is not an error:
    // the property keeps its documented default.
    let node = AccessibilityNode {
        role: control_type_name(unsafe { element.CurrentControlType() }.map_or(0, |id| id.0)),
        name: text(|| unsafe { element.CurrentName() }),
        automation_id: text(|| unsafe { element.CurrentAutomationId() }),
        class_name: text(|| unsafe { element.CurrentClassName() }),
        enabled: flag(|| unsafe { element.CurrentIsEnabled() }, true),
        focused: flag(|| unsafe { element.CurrentHasKeyboardFocus() }, false),
        offscreen: flag(|| unsafe { element.CurrentIsOffscreen() }, false),
        value: value_of(element),
        bounds: bounds_of(element, origin),
        children: Vec::new(),
    };

    let mut children = Vec::new();
    if level < depth {
        // SAFETY: the walker and the element belong to the same automation
        // client, and a child that no longer exists simply ends the walk.
        let mut child = unsafe { walker.GetFirstChildElement(element) }.ok();
        while let Some(current) = child {
            if budget.left == 0 {
                // There is an element the read cannot take: say so instead of
                // returning a tree that looks complete.
                budget.truncated = true;
                break;
            }
            budget.path.push(children.len());
            children.push(read_element(
                &current,
                level + 1,
                depth,
                budget,
                origin,
                walker,
            )?);
            budget.path.pop();
            // SAFETY: as above.
            child = unsafe { walker.GetNextSiblingElement(&current) }.ok();
        }
    } else if unsafe { walker.GetFirstChildElement(element) }.is_ok() {
        // The depth limit cut the elements below this one.
        budget.truncated = true;
    }

    Ok(AccessibilityNode { children, ..node })
}

/// Keep the original interfaces alive until the action finishes in this apartment.
pub(super) fn invoke_selected(
    request: &TreeRequest,
    selector: &str,
    nth: Option<usize>,
    warn: fn(&[String]),
) -> Result<AccessibilityNode> {
    let parsed = select::parse_selector(selector).map_err(Error::Failed)?;
    let _apartment = Apartment::enter()?;
    let mut retained = HashMap::new();
    let tree = read_tree(request, Some(&mut retained))?;
    let window = request.window;
    let search = select::search_tree(window, selector, &parsed, &tree).map_err(Error::Failed)?;
    let resolution = select::choose(search, window, selector, nth).map_err(Error::Failed)?;
    warn(&resolution.warnings);
    invoke_at(&retained, &resolution.element.path, |element| {
        press(window.0, element)
    })?;
    Ok(resolution.element.node)
}

fn invoke_at<T>(
    retained: &HashMap<Vec<usize>, T>,
    path: &[usize],
    press: impl FnOnce(&T) -> Result<()>,
) -> Result<()> {
    // Paths are only meaningful within this snapshot. Never retry a stale target.
    let element = retained
        .get(path)
        .ok_or_else(|| Error::Failed("the selected element is gone, retry".to_string()))?;
    press(element)
}

/// Press the element at `path` through its Invoke pattern, without the mouse.
pub(super) fn invoke(window: WindowHandle, path: &[usize]) -> Result<()> {
    let hwnd = to_hwnd(window);
    let handle = window.0;
    existing(hwnd, handle)?;

    let _apartment = Apartment::enter()?;
    let automation = automation()?;
    // SAFETY: COM is initialized on this thread; both interfaces live until the
    // end of this function.
    let (walker, element) = unsafe {
        (
            automation.ControlViewWalker(),
            automation.ElementFromHandle(hwnd),
        )
    };
    let walker = walker.map_err(|error| failed(handle, error))?;
    let mut element = element.map_err(|error| failed(handle, error))?;

    for (level, index) in path.iter().enumerate() {
        element = child_element(&walker, &element, *index).ok_or_else(|| {
            Error::Failed(format!(
                "the element at step {level} of window {handle} is gone: the accessibility tree \
                 changed while the element was being found, retry"
            ))
        })?;
    }
    press(handle, &element)
}

fn press(handle: i64, element: &IUIAutomationElement) -> Result<()> {
    let label = label_of(element);

    // SAFETY: the pattern belongs to the element this call reached, and it
    // releases itself when it drops.
    let pattern: IUIAutomationInvokePattern =
        unsafe { element.GetCurrentPattern(UIA_InvokePatternId) }
            .and_then(|pattern| pattern.cast())
            .map_err(|error| {
                Error::Failed(format!(
                    "{label} of window {handle} has no Invoke pattern ({error}): click it with \
                     `gentle-view click {handle} --selector` instead"
                ))
            })?;
    // SAFETY: the pattern is the element's own Invoke pattern.
    unsafe { pattern.Invoke() }.map_err(|error| {
        Error::Failed(format!("cannot invoke {label} of window {handle}: {error}"))
    })
}

/// The `nth` child of `element` in the control view, which is the index path the
/// tree reports.
fn child_element(
    walker: &IUIAutomationTreeWalker,
    element: &IUIAutomationElement,
    nth: usize,
) -> Option<IUIAutomationElement> {
    // SAFETY: the walker and the element belong to the same automation client,
    // and a child that no longer exists ends the walk.
    let mut child = unsafe { walker.GetFirstChildElement(element) }.ok()?;
    for _ in 0..nth {
        child = unsafe { walker.GetNextSiblingElement(&child) }.ok()?;
    }
    Some(child)
}

/// `role "name"` of an element, which is how a message names it.
fn label_of(element: &IUIAutomationElement) -> String {
    // SAFETY: both calls only read a property of the element.
    let role = control_type_name(unsafe { element.CurrentControlType() }.map_or(0, |id| id.0));
    format!("{role} \"{}\"", text(|| unsafe { element.CurrentName() }))
}

/// One text property of an element, empty when the provider refuses it.
fn text(read: impl FnOnce() -> windows::core::Result<BSTR>) -> String {
    read().map(|text| text.to_string()).unwrap_or_default()
}

/// One boolean property of an element, `default` when the provider refuses it.
fn flag(read: impl FnOnce() -> windows::core::Result<windows::core::BOOL>, default: bool) -> bool {
    read().map(|value| value.as_bool()).unwrap_or(default)
}

/// The text of the element's Value pattern, when the element has one.
fn value_of(element: &IUIAutomationElement) -> Option<String> {
    // SAFETY: the pattern belongs to the element and releases itself when it
    // drops.
    let pattern: IUIAutomationValuePattern =
        unsafe { element.GetCurrentPattern(UIA_ValuePatternId) }
            .ok()?
            .cast()
            .ok()?;
    // SAFETY: the pattern value belongs to this element.
    unsafe { pattern.CurrentValue() }
        .ok()
        .map(|value| value.to_string())
}

/// The bounds of an element as client-area physical pixels, which is the pixel
/// rectangle a screenshot of the same window shows.
fn bounds_of(element: &IUIAutomationElement, origin: POINT) -> Rect {
    // SAFETY: the call only reads a property of the element.
    let Ok(bounds) = (unsafe { element.CurrentBoundingRectangle() }) else {
        // An element the app cannot place has no area, which is what an empty
        // rectangle says.
        return Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
    };
    Rect {
        x: bounds.left - origin.x,
        y: bounds.top - origin.y,
        width: (bounds.right - bounds.left).max(0) as u32,
        height: (bounds.bottom - bounds.top).max(0) as u32,
    }
}

/// Where the client area of the window starts on the screen, which turns the
/// screen coordinates UI Automation reports into the pixels of a screenshot.
fn client_origin(hwnd: HWND, handle: i64) -> Result<POINT> {
    let mut origin = POINT::default();
    // SAFETY: only reads the geometry of a window the caller validated.
    if !unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool() {
        return Err(Error::Failed(format!(
            "cannot map the client area of window {handle} to the screen"
        )));
    }
    Ok(origin)
}

/// The name of a control type, and `ControlType<id>` for one this build of
/// Windows knows and the table above does not.
fn control_type_name(id: i32) -> String {
    CONTROL_TYPES
        .iter()
        .find(|(control_type, _)| control_type.0 == id)
        .map_or_else(
            || format!("ControlType{id}"),
            |(_, name)| (*name).to_string(),
        )
}

/// The error a UI Automation call reports for the window it was reading.
fn failed(handle: i64, error: impl std::fmt::Display) -> Error {
    Error::Failed(format!(
        "cannot read the accessibility tree of window {handle}: {error} \
         (the app may expose no UI Automation provider)"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invoke_keeps_the_selected_button_when_siblings_reorder() {
        let mut live = ["original", "other"];
        let snapshot = live;
        let retained = HashMap::from([(vec![0], live[0]), (vec![1], live[1])]);
        live.swap(0, 1);
        let mut invoked = Vec::new();
        invoke_at(&retained, &[0], |button| {
            invoked.push(*button);
            Ok(())
        })
        .unwrap();
        assert_ne!(invoked, [live[0]]);
        assert_eq!(invoked, [snapshot[0]]);
    }

    #[test]
    fn stale_target_is_not_retried_on_a_replacement() {
        let retained = HashMap::from([(vec![0], "original")]);
        let mut attempts = Vec::new();
        let result = invoke_at(&retained, &[0], |button| {
            attempts.push(*button);
            Err(Error::Failed("stale".into()))
        });
        assert_eq!(result, Err(Error::Failed("stale".into())));
        assert_eq!(attempts, ["original"]);
    }
}
