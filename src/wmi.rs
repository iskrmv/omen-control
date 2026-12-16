//! Minimal WMI client: HP BIOS calls, ACPI thermal zones and the OMEN key.
use omen_core::firmware::{Firmware, FwError};
use std::mem::ManuallyDrop;
use windows::core::{w, Interface, Result, BSTR, PCWSTR};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::*;
use windows::Win32::System::Wmi::*;

/// Initialise COM for the calling thread. Security is process-wide, so only
/// the first call takes effect and later ones are expected to fail.
pub fn init_thread() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = CoInitializeSecurity(
            None,
            -1,
            None,
            None,
            RPC_C_AUTHN_LEVEL_DEFAULT,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
            None,
        );
    }
}

fn blanket(proxy: &impl Interface) -> Result<()> {
    unsafe {
        CoSetProxyBlanket(
            &proxy.cast::<windows::core::IUnknown>()?,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
    }
}

fn unknown_variant(object: &IWbemClassObject) -> Result<VARIANT> {
    let unknown: windows::core::IUnknown = object.cast()?;
    let mut v = VARIANT::default();
    unsafe {
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_UNKNOWN;
        inner.Anonymous.punkVal = ManuallyDrop::new(Some(unknown));
    }
    Ok(v)
}

fn bytes_variant(bytes: &[u8]) -> Result<VARIANT> {
    unsafe {
        let array = SafeArrayCreateVector(VT_UI1, 0, bytes.len() as u32);
        if array.is_null() {
            return Err(E_FAIL.into());
        }
        let mut data = std::ptr::null_mut();
        if let Err(e) = SafeArrayAccessData(array, &mut data) {
            let _ = SafeArrayDestroy(array);
            return Err(e);
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), data as *mut u8, bytes.len());
        let _ = SafeArrayUnaccessData(array);
        let mut v = VARIANT::default();
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VARENUM(VT_ARRAY.0 | VT_UI1.0);
        inner.Anonymous.parray = array; // freed when the VARIANT is cleared
        Ok(v)
    }
}

fn variant_bytes(v: &VARIANT) -> Option<Vec<u8>> {
    unsafe {
        let inner = &*v.Anonymous.Anonymous;
        if inner.vt.0 != VT_ARRAY.0 | VT_UI1.0 || inner.Anonymous.parray.is_null() {
            return None;
        }
        let array = inner.Anonymous.parray;
        let len = SafeArrayGetUBound(array, 1).ok()? - SafeArrayGetLBound(array, 1).ok()? + 1;
        let mut data = std::ptr::null_mut();
        SafeArrayAccessData(array, &mut data).ok()?;
        let out = std::slice::from_raw_parts(data as *const u8, len.max(0) as usize).to_vec();
        let _ = SafeArrayUnaccessData(array);
        Some(out)
    }
}

fn variant_i32(v: &VARIANT) -> Option<i32> {
    unsafe {
        let inner = &*v.Anonymous.Anonymous;
        match inner.vt {
            VT_I4 => Some(inner.Anonymous.lVal),
            VT_UI4 => Some(inner.Anonymous.ulVal as i32),
            _ => None,
        }
    }
}

fn get(object: &IWbemClassObject, name: PCWSTR) -> Result<VARIANT> {
    let mut v = VARIANT::default();
    unsafe { object.Get(name, 0, &mut v, None, None)? };
    Ok(v)
}

fn get_string(object: &IWbemClassObject, name: PCWSTR) -> Option<String> {
    let v = get(object, name).ok()?;
    unsafe {
        let inner = &*v.Anonymous.Anonymous;
        (inner.vt == VT_BSTR).then(|| inner.Anonymous.bstrVal.to_string())
    }
}

fn get_object(object: &IWbemClassObject, name: PCWSTR) -> Result<IWbemClassObject> {
    let v = get(object, name)?;
    unsafe {
        let inner = &*v.Anonymous.Anonymous;
        if inner.vt != VT_UNKNOWN {
            return Err(E_FAIL.into());
        }
        inner.Anonymous.punkVal.as_ref().ok_or(E_FAIL)?.cast()
    }
}

fn put(object: &IWbemClassObject, name: PCWSTR, value: &VARIANT) -> Result<()> {
    unsafe { object.Put(name, 0, value, 0) }
}

pub struct Wmi(IWbemServices);

impl Wmi {
    pub fn connect(namespace: &str) -> Result<Self> {
        unsafe {
            let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
            let none = BSTR::new();
            let services = locator.ConnectServer(&BSTR::from(namespace), &none, &none, &none, 0, &none, None)?;
            blanket(&services)?;
            Ok(Self(services))
        }
    }

    fn class(&self, name: &str) -> Result<IWbemClassObject> {
        let mut out = None;
        unsafe { self.0.GetObject(&BSTR::from(name), WBEM_FLAG_RETURN_WBEM_COMPLETE, None, Some(&mut out), None)? };
        out.ok_or_else(|| E_FAIL.into())
    }

    pub fn query(&self, wql: &str) -> Result<Vec<IWbemClassObject>> {
        let mut rows = vec![];
        unsafe {
            let list = self.0.ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from(wql),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )?;
            blanket(&list)?;
            loop {
                let mut row = [None];
                let mut count = 0;
                list.Next(5000, &mut row, &mut count).ok()?;
                match row[0].take() {
                    Some(r) if count == 1 => rows.push(r),
                    _ => return Ok(rows),
                }
            }
        }
    }

    /// ACPI thermal zones as (name, °C).
    pub fn thermal_zones(&self) -> Vec<(String, f32)> {
        let rows = self
            .query("SELECT InstanceName, CurrentTemperature FROM MSAcpi_ThermalZoneTemperature")
            .unwrap_or_default();
        rows.iter()
            .filter_map(|r| {
                let tenths = variant_i32(&get(r, w!("CurrentTemperature")).ok()?)?;
                let path = get_string(r, w!("InstanceName"))?;
                let name = path.rsplit('\\').next().unwrap_or(&path).trim_end_matches("_0");
                Some((format!("ACPI zone {name}"), tenths as f32 / 10.0 - 273.15))
            })
            .collect()
    }
}

/// HP BIOS access through the `hpqBIntM` class, which Windows creates from the
/// laptop's own ACPI tables. No kernel driver is involved.
pub struct HpBios {
    wmi: Wmi,
    path: BSTR,
    method_class: IWbemClassObject,
    data_class: IWbemClassObject,
}

impl HpBios {
    pub fn open() -> std::result::Result<Self, String> {
        let wmi = Wmi::connect("root\\wmi").map_err(|e| format!("WMI is not available ({})", e.message()))?;
        let missing =
            |e: windows::core::Error| format!("the HP BIOS interface was not found in WMI (0x{:08X})", e.code().0);
        let method_class = wmi.class("hpqBIntM").map_err(missing)?;
        let data_class = wmi.class("hpqBDataIn").map_err(missing)?;
        let path = wmi
            .query("SELECT * FROM hpqBIntM")
            .map_err(missing)?
            .iter()
            .find_map(|i| get_string(i, w!("__RELPATH")))
            .ok_or("the HP BIOS interface has no active instance")?;
        Ok(Self { wmi, path: BSTR::from(path), method_class, data_class })
    }

    fn call(&self, kind: u32, input: &[u8], out_len: usize) -> Result<(u32, Option<Vec<u8>>)> {
        let method = format!("hpqBIOSInt{out_len}\0").encode_utf16().collect::<Vec<u16>>();
        let method = PCWSTR(method.as_ptr());
        unsafe {
            let data = self.data_class.SpawnInstance(0)?;
            put(&data, w!("Sign"), &bytes_variant(b"SECU")?)?;
            put(&data, w!("Command"), &VARIANT::from(0x20008i32))?;
            put(&data, w!("CommandType"), &VARIANT::from(kind as i32))?;
            put(&data, w!("Size"), &VARIANT::from(input.len() as i32))?;
            put(&data, w!("hpqBData"), &bytes_variant(input)?)?;

            let mut signature = None;
            self.method_class.GetMethod(method, 0, &mut signature, std::ptr::null_mut())?;
            let args = signature.ok_or(E_FAIL)?.SpawnInstance(0)?;
            put(&args, w!("InData"), &unknown_variant(&data)?)?;

            let mut reply = None;
            self.wmi.0.ExecMethod(
                &self.path,
                &BSTR::from_wide(method.as_wide()),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                &args,
                Some(&mut reply),
                None,
            )?;
            let out = get_object(&reply.ok_or(E_FAIL)?, w!("OutData"))?;
            let code = variant_i32(&get(&out, w!("rwReturnCode"))?).ok_or(E_FAIL)?;
            let bytes = if out_len > 0 { variant_bytes(&get(&out, w!("Data"))?) } else { Some(vec![]) };
            Ok((code as u32, bytes))
        }
    }
}

impl Firmware for HpBios {
    fn query(&mut self, kind: u32, input: &[u8], out_len: usize) -> std::result::Result<Vec<u8>, FwError> {
        match self.call(kind, input, out_len) {
            Err(e) => Err(FwError::Transport(format!("{} (0x{:08X})", e.message(), e.code().0))),
            Ok((0, Some(data))) if data.len() >= out_len => Ok(data),
            Ok((0, data)) => Err(FwError::Transport(format!(
                "the firmware reply has {} bytes instead of {out_len}",
                data.map_or(0, |d| d.len())
            ))),
            Ok((code, _)) => Err(FwError::Firmware(code)),
        }
    }
}

/// Block the calling thread and run `pressed` whenever the OMEN key is hit.
pub fn watch_omen_key(mut pressed: impl FnMut()) -> Result<()> {
    init_thread();
    let wmi = Wmi::connect("root\\wmi")?;
    unsafe {
        let events = wmi.0.ExecNotificationQuery(
            &BSTR::from("WQL"),
            &BSTR::from("SELECT * FROM hpqBEvnt WHERE eventData = 8613 AND eventId = 29"),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )?;
        blanket(&events)?;
        loop {
            let mut row = [None];
            let mut count = 0;
            events.Next(WBEM_INFINITE, &mut row, &mut count).ok()?;
            if count == 1 {
                pressed();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn byte_arrays_survive_a_variant() {
        for len in [0usize, 4, 16, 128] {
            let data: Vec<u8> = (0..len as u8).collect();
            assert_eq!(variant_bytes(&bytes_variant(&data).unwrap()).unwrap(), data);
        }
    }
    #[test]
    fn queries_and_missing_hp_interface() {
        init_thread();
        let wmi = Wmi::connect("root\\cimv2").unwrap();
        let rows = wmi.query("SELECT * FROM Win32_OperatingSystem").unwrap();
        assert_eq!(rows.len(), 1);
        assert!(get_string(&rows[0], w!("Caption")).is_some());
        // Objects must survive the round trip used for InData and OutData.
        assert!(unknown_variant(&rows[0]).is_ok());
        println!("HP interface: {:?}", HpBios::open().err());
    }
}
