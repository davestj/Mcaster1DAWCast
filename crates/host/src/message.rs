//! Messages between a plugin's parts, such as its sound and its window. The host makes them; the
//! plugin fills them in and passes them on itself.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_void};
use std::ptr::null;

use vst3::Steinberg::Vst::{IAttributeList_::AttrID, *};
use vst3::Steinberg::*;
use vst3::{Class, ComWrapper};

enum Value {
    Int(i64),
    Float(f64),
    /// With its closing zero.
    Text(Vec<TChar>),
    Bytes(Vec<u8>),
}

#[derive(Default)]
pub struct Attributes(RefCell<HashMap<CString, Value>>);

impl Class for Attributes {
    type Interfaces = (IAttributeList,);
}

impl Attributes {
    unsafe fn put(&self, id: AttrID, value: Value) -> tresult {
        if id.is_null() {
            return kInvalidArgument;
        }
        self.0.borrow_mut().insert(unsafe { CStr::from_ptr(id) }.to_owned(), value);
        kResultOk
    }

    unsafe fn with(&self, id: AttrID, take: impl FnOnce(&Value) -> bool) -> tresult {
        if id.is_null() {
            return kInvalidArgument;
        }
        let all = self.0.borrow();
        if all.get(unsafe { CStr::from_ptr(id) }).is_some_and(take) { kResultOk } else { kResultFalse }
    }
}

impl IAttributeListTrait for Attributes {
    unsafe fn setInt(&self, id: AttrID, value: int64) -> tresult {
        unsafe { self.put(id, Value::Int(value)) }
    }
    unsafe fn getInt(&self, id: AttrID, value: *mut int64) -> tresult {
        let take = |v: &Value| matches!(v, Value::Int(i) if { unsafe { *value = *i }; true });
        unsafe { self.with(id, take) }
    }
    unsafe fn setFloat(&self, id: AttrID, value: f64) -> tresult {
        unsafe { self.put(id, Value::Float(value)) }
    }
    unsafe fn getFloat(&self, id: AttrID, value: *mut f64) -> tresult {
        let take = |v: &Value| matches!(v, Value::Float(f) if { unsafe { *value = *f }; true });
        unsafe { self.with(id, take) }
    }
    unsafe fn setString(&self, id: AttrID, string: *const TChar) -> tresult {
        if string.is_null() {
            return kInvalidArgument;
        }
        unsafe {
            let length = (0..).take_while(|i| *string.add(*i) != 0).count();
            self.put(id, Value::Text(std::slice::from_raw_parts(string, length + 1).to_vec()))
        }
    }
    /// The room is given in bytes. What doesn't fit is cut off.
    unsafe fn getString(&self, id: AttrID, string: *mut TChar, room: uint32) -> tresult {
        let room = room as usize / size_of::<TChar>();
        let take = |v: &Value| {
            let Value::Text(t) = v else { return false };
            let n = t.len().min(room);
            if n > 0 {
                unsafe {
                    std::ptr::copy_nonoverlapping(t.as_ptr(), string, n);
                    *string.add(n - 1) = 0;
                }
            }
            n > 0
        };
        unsafe { self.with(id, take) }
    }
    unsafe fn setBinary(&self, id: AttrID, data: *const c_void, size: uint32) -> tresult {
        if data.is_null() && size > 0 {
            return kInvalidArgument;
        }
        let bytes = if size == 0 { Vec::new() } else { unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size as usize) }.to_vec() };
        unsafe { self.put(id, Value::Bytes(bytes)) }
    }
    /// The bytes stay ours, for as long as the message lives or until they are replaced.
    unsafe fn getBinary(&self, id: AttrID, data: *mut *const c_void, size: *mut uint32) -> tresult {
        let take = |v: &Value| {
            let Value::Bytes(b) = v else { return false };
            unsafe { (*data, *size) = (b.as_ptr().cast(), b.len() as uint32) };
            true
        };
        unsafe { self.with(id, take) }
    }
}

pub struct Message {
    id: RefCell<Option<CString>>,
    attributes: ComWrapper<Attributes>,
}

impl Default for Message {
    fn default() -> Self {
        Self { id: RefCell::default(), attributes: ComWrapper::new(Attributes::default()) }
    }
}

impl Class for Message {
    type Interfaces = (IMessage,);
}

impl IMessageTrait for Message {
    unsafe fn getMessageID(&self) -> FIDString {
        self.id.borrow().as_ref().map_or(null(), |i| i.as_ptr())
    }
    unsafe fn setMessageID(&self, id: FIDString) {
        let id = (!id.is_null()).then(|| unsafe { CStr::from_ptr(id) }.to_owned());
        self.id.replace(id);
    }
    /// Borrowed: it lives as long as the message.
    unsafe fn getAttributes(&self) -> *mut IAttributeList {
        self.attributes.as_com_ref::<IAttributeList>().unwrap().as_ptr()
    }
}
