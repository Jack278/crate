//! Dragging files between Crate and other programs.

use std::rc::Rc;

use windows::core::{implement, Ref, BOOL, HRESULT};
use windows::Win32::Foundation::{
    DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, POINTL, RPC_E_WRONG_THREAD,
    S_OK,
};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, IDropTarget, IDropTarget_Impl, RegisterDragDrop,
    ReleaseStgMedium, RevokeDragDrop, CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
    DROPEFFECT_MOVE, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::{
    MK_CONTROL, MK_LBUTTON, MK_RBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS,
};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

use crate::com::ThreadBound;
use crate::files::data_object;
use crate::text::from_wide;
use crate::window::Window;
use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    None,
    Copy,
    Move,
    /// The target will open the files, not move them anywhere.
    Open,
}

impl Effect {
    fn raw(self) -> DROPEFFECT {
        match self {
            Effect::None => DROPEFFECT_NONE,
            Effect::Copy => DROPEFFECT_COPY,
            Effect::Move => DROPEFFECT_MOVE,
            Effect::Open => DROPEFFECT_LINK,
        }
    }
}

/// A window that accepts files. Positions are in client coordinates.
pub trait DropTarget {
    /// Called as the files move. Returns what dropping them here would do.
    /// `forced` is what Ctrl or Shift asks for.
    fn over(&self, x: i32, y: i32, files: &[String], forced: Option<Effect>) -> Effect;
    fn left(&self);
    fn dropped(&self, x: i32, y: i32, files: Vec<String>, effect: Effect);
}

// Not agile: OLE only calls this on the thread that registered it.
#[implement(IDropTarget, Agile = false)]
struct Target(ThreadBound<TargetState>);

struct TargetState {
    window: Window,
    handler: Rc<dyn DropTarget>,
    files: std::cell::RefCell<Vec<String>>,
}

impl TargetState {
    fn over(&self, keys: MODIFIERKEYS_FLAGS, at: &POINTL, allowed: DROPEFFECT) -> Effect {
        let files = self.files.borrow();
        if files.is_empty() {
            return Effect::None;
        }
        let forced = match (keys.contains(MK_CONTROL), keys.contains(MK_SHIFT)) {
            (true, false) => Some(Effect::Copy),
            (false, true) => Some(Effect::Move),
            _ => None,
        };
        let (x, y) = self.window.to_client(at.x, at.y);
        let effect = self.handler.over(x, y, &files, forced);
        if allowed.contains(effect.raw()) {
            effect
        } else if effect != Effect::None && allowed.contains(DROPEFFECT_COPY) {
            // Opening a file, or moving one that may not be moved, still works
            // as a copy from the source's point of view.
            if effect == Effect::Open {
                Effect::Open
            } else {
                Effect::Copy
            }
        } else {
            Effect::None
        }
    }

    /// The cursor to show. `Open` falls back to the copy cursor.
    fn shown(effect: Effect, allowed: DROPEFFECT) -> DROPEFFECT {
        if effect == Effect::Open && !allowed.contains(DROPEFFECT_LINK) {
            DROPEFFECT_COPY
        } else {
            effect.raw()
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        if let Some(state) = self.0.get() {
            let files = data.as_ref().map(read_files).unwrap_or_default();
            state.files.replace(files);
        }
        self.DragOver(keys, at, effect)
    }

    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let Some(state) = self.0.get() else {
            return Err(RPC_E_WRONG_THREAD.into());
        };
        // SAFETY: OLE passes a valid pointer that holds what the source allows
        // and receives our answer.
        unsafe {
            let allowed = *effect;
            *effect = TargetState::shown(state.over(keys, at, allowed), allowed);
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if let Some(state) = self.0.get() {
            state.files.take();
            state.handler.left();
        }
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let Some(state) = self.0.get() else {
            return Err(RPC_E_WRONG_THREAD.into());
        };
        if let Some(data) = data.as_ref() {
            state.files.replace(read_files(data));
        }
        // SAFETY: as in `DragOver`.
        let allowed = unsafe { *effect };
        let chosen = state.over(keys, at, allowed);
        let files = state.files.take();
        // We do the moving ourselves. Reporting a move would make some
        // sources delete the files a second time.
        // SAFETY: as in `DragOver`.
        unsafe {
            *effect = match chosen {
                Effect::Move => DROPEFFECT_NONE,
                other => TargetState::shown(other, allowed),
            }
        };
        state.handler.left();
        if chosen != Effect::None {
            let (x, y) = state.window.to_client(at.x, at.y);
            state.handler.dropped(x, y, files, chosen);
        }
        Ok(())
    }
}

pub(crate) fn read_files(data: &IDataObject) -> Vec<String> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    };
    // SAFETY: we ask for global memory and release the medium afterwards. Each
    // buffer is sized from the length that the call reported.
    unsafe {
        let Ok(mut medium) = data.GetData(&format) else {
            return Vec::new();
        };
        let drop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        let files = (0..count)
            .map(|i| {
                let len = DragQueryFileW(drop, i, None) as usize;
                let mut name = vec![0u16; len + 1];
                DragQueryFileW(drop, i, Some(&mut name));
                from_wide(&name)
            })
            .filter(|f| !f.is_empty())
            .collect();
        ReleaseStgMedium(&mut medium);
        files
    }
}

/// Lets files be dropped on a window until this value is dropped.
pub struct Registration(Window);

/// Needs `Com::for_windows` on this thread.
pub fn accept(window: &Window, handler: Rc<dyn DropTarget>) -> Result<Registration> {
    let target: IDropTarget = Target(ThreadBound::new(TargetState {
        window: *window,
        handler,
        files: Default::default(),
    }))
    .into();
    // SAFETY: the window belongs to this thread. OLE keeps its own reference.
    unsafe { RegisterDragDrop(window.0, &target) }?;
    Ok(Registration(*window))
}

impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: matches the registration above.
        let _ = unsafe { RevokeDragDrop(self.0 .0) };
    }
}

#[implement(IDropSource)]
struct Source;

impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() || keys.contains(MK_RBUTTON) {
            DRAGDROP_S_CANCEL
        } else if !keys.contains(MK_LBUTTON) {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Drag files out to any program. Returns when the user lets go. Windows keeps
/// delivering messages meanwhile, so nothing freezes.
pub fn drag_out(files: &[String]) -> Result<()> {
    let data = data_object(files)?;
    let source: IDropSource = Source.into();
    let mut effect = DROPEFFECT_NONE;
    let allowed = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
    // SAFETY: both objects outlive the call and `effect` is a live local.
    let result = unsafe { DoDragDrop(&data, &source, allowed, &mut effect) };
    result.ok()
}
