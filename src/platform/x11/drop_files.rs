//! Xdnd v5。只接收本机 file URI，使用与普通剪贴板分离的属性。
use super::*;

unsafe extern "C" {
    fn XTranslateCoordinates(
        display: *mut Display,
        src: XWindow,
        dst: XWindow,
        x: c_int,
        y: c_int,
        dx: *mut c_int,
        dy: *mut c_int,
        child: *mut XWindow,
    ) -> c_int;
}
pub(super) struct DropFiles {
    enter: Atom,
    leave: Atom,
    position: Atom,
    status: Atom,
    drop: Atom,
    finished: Atom,
    copy: Atom,
    pub(super) selection: Atom,
    uri: Atom,
    property: Atom,
    source: XWindow,
    point: Option<(f64, f64)>,
    waiting: bool,
}
impl DropFiles {
    pub(super) fn new(display: *mut Display, window: XWindow, atom: impl Fn(&CStr) -> Atom) -> Self {
        let version: c_ulong = 5;
        unsafe {
            XChangeProperty(
                display,
                window,
                atom(c"XdndAware"),
                XA_ATOM,
                32,
                PROP_MODE_REPLACE,
                (&version as *const c_ulong).cast(),
                1,
            );
        }
        Self {
            enter: atom(c"XdndEnter"),
            leave: atom(c"XdndLeave"),
            position: atom(c"XdndPosition"),
            status: atom(c"XdndStatus"),
            drop: atom(c"XdndDrop"),
            finished: atom(c"XdndFinished"),
            copy: atom(c"XdndActionCopy"),
            selection: atom(c"XdndSelection"),
            uri: atom(c"text/uri-list"),
            property: atom(c"CONGMINAL_DROP"),
            source: 0,
            point: None,
            waiting: false,
        }
    }
}
impl Window {
    fn reply_drop(&self, finished: bool, ok: bool) {
        let d = &self.dnd;
        let mut data = [0; 5];
        data[0] = self.window as c_long;
        data[1] = c_long::from(ok);
        if !finished {
            data[1] |= 2;
        }
        if ok {
            data[if finished { 2 } else { 4 }] = d.copy as c_long;
        }
        let mut event = XEvent {
            client: XClientMessageEvent {
                type_: CLIENT_MESSAGE,
                serial: 0,
                send_event: 1,
                display: self.display,
                window: d.source,
                message_type: if finished { d.finished } else { d.status },
                format: 32,
                data,
            },
        };
        unsafe {
            XSendEvent(self.display, d.source, 0, 0, &mut event);
        }
    }
    pub(super) fn drop_message(&mut self, event: XClientMessageEvent) {
        let source = event.data[0] as XWindow;
        if source == 0 || event.format != 32 || event.window != self.window {
            return;
        }
        let ty = event.message_type;
        if ty == self.dnd.enter {
            self.dnd.source = source;
            self.dnd.point = None;
            self.dnd.waiting = false;
        } else if self.dnd.source == source {
            if ty == self.dnd.leave {
                self.dnd.source = 0;
            } else if ty == self.dnd.position {
                let coords = event.data[2];
                let (mut x, mut y, mut child) = (0, 0, 0);
                let found = unsafe {
                    XTranslateCoordinates(
                        self.display,
                        XRootWindow(self.display, self.screen),
                        self.window,
                        (coords >> 16) as i16 as i32,
                        coords as i16 as i32,
                        &mut x,
                        &mut y,
                        &mut child,
                    )
                };
                self.dnd.point = (found != 0).then_some((x as f64, y as f64));
                self.reply_drop(false, found != 0);
            } else if ty == self.dnd.drop && self.dnd.point.is_some() && !self.dnd.waiting {
                self.dnd.waiting = true;
                unsafe {
                    XDeleteProperty(self.display, self.window, self.dnd.property);
                    XConvertSelection(
                        self.display,
                        self.dnd.selection,
                        self.dnd.uri,
                        self.dnd.property,
                        self.window,
                        event.data[2] as c_ulong,
                    );
                }
            }
        }
    }
    pub(super) fn drop_selection(&mut self, event: XSelectionEvent) -> Vec<Event> {
        let d = &mut self.dnd;
        if !d.waiting || d.source == 0 || event.requestor != self.window || event.target != d.uri {
            return vec![];
        }
        d.waiting = false;
        let Some((x, y)) = d.point.take() else {
            return vec![];
        };
        let mut result = None;
        if event.property == d.property {
            let (mut ty, mut format, mut count, mut left, mut data) = (0, 0, 0, 0, null_mut());
            // SAFETY: Xlib 的返回缓冲在检查类型、长度之后借用，随后用 XFree 释放。
            unsafe {
                let rc = XGetWindowProperty(
                    self.display,
                    self.window,
                    d.property,
                    0,
                    32768,
                    1,
                    d.uri,
                    &mut ty,
                    &mut format,
                    &mut count,
                    &mut left,
                    &mut data,
                );
                if !data.is_null() {
                    if rc == 0 && format == 8 && ty == d.uri && left == 0 && count <= 131072 {
                        result = super::super::decode_file_uris(std::slice::from_raw_parts(data, count as usize));
                    }
                    XFree(data.cast());
                }
                XDeleteProperty(self.display, self.window, d.property);
            }
        }
        self.reply_drop(true, result.is_some());
        self.dnd.source = 0;
        result.map(|paths| Event::FilesDropped { paths, x, y }).into_iter().collect()
    }
}
