use std::{mem::size_of, ptr::null_mut, sync::mpsc};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, E_FAIL, E_UNEXPECTED, ERROR_FILE_NOT_FOUND, HANDLE, HLOCAL, LocalFree,
        },
        Globalization::{CSTR_EQUAL, CompareStringOrdinal},
        Security::{
            Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_QUERY, TOKEN_USER,
            TokenUser,
        },
        System::{
            Com::*,
            Ole::{SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound},
            Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
            Threading::{GetCurrentProcess, OpenProcessToken},
            Variant::{VARIANT, VT_ARRAY, VT_BSTR, VT_NULL},
            Wmi::*,
        },
    },
    core::{BSTR, Error, HRESULT, HSTRING, PCWSTR, PWSTR, Result, w},
};

const USERS_HIVE: i32 = 0x80000003u32 as i32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Loading,
    Applying,
    Ready(bool),
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    Read,
    Write(bool),
}

type Request = (u64, Operation);
type Completion = (Request, std::result::Result<bool, String>);

pub struct Worker {
    state: State,
    requests: mpsc::Sender<Request>,
    completions: mpsc::Receiver<Completion>,
    generation: u64,
    read_pending: bool,
}

impl Worker {
    pub fn start(notify: impl Fn() + Send + 'static) -> Self {
        let (requests, incoming) = mpsc::channel::<Request>();
        let (outgoing, completions) = mpsc::channel();
        std::thread::spawn(move || {
            for request in incoming {
                let result = match request.1 {
                    Operation::Read => enabled(),
                    Operation::Write(value) => set_enabled(value).map(|()| value),
                };
                if outgoing.send((request, result)).is_err() {
                    break;
                }
                notify();
            }
        });
        Self {
            state: State::Loading,
            requests,
            completions,
            generation: 0,
            read_pending: false,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn refresh(&mut self) {
        if self.read_pending || self.state == State::Applying {
            return;
        }
        if self.state == State::Unavailable {
            self.state = State::Loading;
        }
        self.read_pending = true;
        self.send(Operation::Read);
    }

    pub fn toggle(&mut self) {
        if let State::Ready(enabled) = self.state {
            self.state = State::Applying;
            self.send(Operation::Write(!enabled));
        }
    }

    fn send(&mut self, operation: Operation) {
        self.generation += 1;
        if self.requests.send((self.generation, operation)).is_err() {
            self.disconnected();
        }
    }

    fn disconnected(&mut self) {
        self.read_pending = false;
        self.state = State::Unavailable;
    }

    pub fn poll(&mut self) -> Option<String> {
        loop {
            let ((generation, operation), result) = match self.completions.try_recv() {
                Ok(completion) => completion,
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.disconnected();
                    return None;
                }
            };
            if operation == Operation::Read {
                self.read_pending = false;
            }
            if generation != self.generation {
                continue;
            }
            match result {
                Ok(enabled) => self.state = State::Ready(enabled),
                Err(err) => {
                    self.state = State::Unavailable;
                    if matches!(operation, Operation::Write(_)) {
                        self.refresh();
                        return Some(err);
                    }
                }
            }
        }
    }
}

fn enabled() -> std::result::Result<bool, String> {
    with_registry(|registry| registry.enabled())
}

fn set_enabled(enabled: bool) -> std::result::Result<(), String> {
    with_registry(|registry| {
        let mut values = vec![("sValueName", VARIANT::from("LullNudge"))];
        let method = if enabled {
            let (status, _) = registry.call("CreateKey", &[])?;
            check_status(status)?;
            values.push(("sValue", VARIANT::from(registry.command.clone())));
            "SetStringValue"
        } else {
            "DeleteValue"
        };
        let (status, _) = registry.call(method, &values)?;
        check_status(status)?;
        if registry.enabled()? != enabled {
            return Err(Error::new(E_FAIL, "自启设置没有在 Windows 系统侧生效"));
        }
        Ok(())
    })
}

// WMI's registry provider runs outside the caller's private registry view.
fn with_registry<T>(
    operation: impl FnOnce(&Registry) -> Result<T>,
) -> std::result::Result<T, String> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() }
        .map_err(|error| format!("开机自启设置失败：{error}"))?;
    let result = (|| {
        let registry = Registry::connect()?;
        operation(&registry)
    })();
    unsafe {
        CoUninitialize();
    }
    result.map_err(|error| format!("开机自启设置失败：{error}"))
}

struct Registry {
    service: IWbemServices,
    provider: IWbemClassObject,
    key: BSTR,
    command: BSTR,
}

impl Registry {
    fn connect() -> Result<Self> {
        unsafe {
            let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
            let empty = BSTR::new();
            let service = locator.ConnectServer(
                &BSTR::from("ROOT\\DEFAULT"),
                &empty,
                &empty,
                &empty,
                WBEM_FLAG_CONNECT_USE_MAX_WAIT.0,
                &empty,
                None,
            )?;
            CoSetProxyBlanket(
                &service,
                RPC_C_AUTHN_WINNT,
                RPC_C_AUTHZ_NONE,
                None,
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            )?;
            let mut provider = None;
            service.GetObject(
                &BSTR::from("StdRegProv"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                Some(&mut provider),
                None,
            )?;
            let exe = std::env::current_exe()?;
            Ok(Self {
                service,
                provider: provider.unwrap(),
                key: format!(
                    "{}\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                    user_sid()?
                )
                .into(),
                command: format!("\"{}\"", exe.display()).into(),
            })
        }
    }

    fn call(&self, method: &str, values: &[(&str, VARIANT)]) -> Result<(u32, IWbemClassObject)> {
        unsafe {
            let mut signature = None;
            self.provider
                .GetMethod(&HSTRING::from(method), 0, &mut signature, null_mut())?;
            let parameters = signature.unwrap().SpawnInstance(0)?;
            parameters.Put(w!("hDefKey"), 0, &VARIANT::from(USERS_HIVE), 0)?;
            parameters.Put(w!("sSubKeyName"), 0, &VARIANT::from(self.key.clone()), 0)?;
            for (name, value) in values {
                parameters.Put(&HSTRING::from(*name), 0, value, 0)?;
            }
            let mut output = None;
            self.service.ExecMethod(
                &BSTR::from("StdRegProv"),
                &BSTR::from(method),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                &parameters,
                Some(&mut output),
                None,
            )?;
            let output = output.unwrap();
            let status = u32::try_from(&property(&output, w!("ReturnValue"))?)?;
            Ok((status, output))
        }
    }

    fn enabled(&self) -> Result<bool> {
        let (status, names) = self.call("EnumValues", &[])?;
        if status == ERROR_FILE_NOT_FOUND.0 {
            return Ok(false);
        }
        check_status(status)?;
        let names = property(&names, w!("sNames"))?;
        if names.vt() == VT_NULL {
            return Ok(false);
        }
        if names.vt().0 != (VT_ARRAY.0 | VT_BSTR.0) {
            return Err(Error::new(E_UNEXPECTED, "Windows 自启项名称列表类型错误"));
        }
        unsafe {
            let array = names.Anonymous.Anonymous.Anonymous.parray;
            for index in SafeArrayGetLBound(array, 1)?..=SafeArrayGetUBound(array, 1)? {
                let mut name = BSTR::new();
                SafeArrayGetElement(array, &index, (&mut name as *mut BSTR).cast())?;
                if name.to_string().eq_ignore_ascii_case("LullNudge") {
                    let (status, output) = self.call(
                        "GetStringValue",
                        &[("sValueName", VARIANT::from("LullNudge"))],
                    )?;
                    check_status(status)?;
                    return matches_command(
                        &BSTR::try_from(&property(&output, w!("sValue"))?)?,
                        &self.command,
                    );
                }
            }
        }
        Ok(false)
    }
}

fn matches_command(actual: &BSTR, expected: &BSTR) -> Result<bool> {
    let comparison = unsafe { CompareStringOrdinal(actual, expected, true) };
    if comparison.0 == 0 {
        return Err(Error::from_thread());
    }
    Ok(comparison == CSTR_EQUAL)
}

fn property(object: &IWbemClassObject, name: PCWSTR) -> Result<VARIANT> {
    let mut value = VARIANT::default();
    unsafe {
        object.Get(name, 0, &mut value, None, None)?;
    }
    Ok(value)
}

fn check_status(status: u32) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(Error::from_hresult(HRESULT::from_win32(status)))
    }
}

fn user_sid() -> Result<BSTR> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let mut bytes = 0;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut bytes);
        let mut buffer = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
        let result = GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            bytes,
            &mut bytes,
        );
        CloseHandle(token)?;
        result?;
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut sid = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut sid)?;
        let text = BSTR::from_wide(sid.as_wide());
        LocalFree(Some(HLOCAL(sid.0.cast())));
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_command_matches_the_same_windows_path_regardless_of_case() {
        let registered = BSTR::from(r#""C:\Tools\LullNudge\LullNudge.exe""#);
        assert!(
            matches_command(
                &registered,
                &BSTR::from(r#""c:\tools\lullnudge\lullnudge.exe""#),
            )
            .unwrap()
        );
        assert!(
            !matches_command(&registered, &BSTR::from(r#""C:\Tools\LullNudge\Other.exe""#),)
                .unwrap()
        );
    }

    #[test]
    fn disconnect_during_request_or_completion_leaves_no_pending_operation() {
        for write in [false, true] {
            for disconnect_before_send in [false, true] {
                let (mut worker, incoming, outgoing) = worker_channels();
                if disconnect_before_send {
                    drop(incoming);
                }
                if write {
                    worker.state = State::Ready(false);
                    worker.toggle();
                } else {
                    worker.refresh();
                }
                if !disconnect_before_send {
                    drop(outgoing);
                    assert_eq!(worker.poll(), None);
                }
                assert_eq!(worker.state(), State::Unavailable);
                assert!(!worker.read_pending);
            }
        }
    }

    fn worker_channels() -> (Worker, mpsc::Receiver<Request>, mpsc::Sender<Completion>) {
        let (requests, incoming) = mpsc::channel();
        let (outgoing, completions) = mpsc::channel();
        let worker = Worker {
            state: State::Loading,
            requests,
            completions,
            generation: 0,
            read_pending: false,
        };
        (worker, incoming, outgoing)
    }

    #[test]
    fn refreshes_coalesce_and_old_reads_cannot_override_writes() {
        let (mut worker, incoming, outgoing) = worker_channels();
        worker.refresh();
        worker.refresh();
        let initial = incoming.try_recv().unwrap();
        assert_eq!(initial.1, Operation::Read);
        assert!(incoming.try_recv().is_err());
        outgoing.send((initial, Ok(false))).unwrap();
        assert_eq!(worker.poll(), None);
        assert_eq!(worker.state(), State::Ready(false));

        worker.refresh();
        let read = incoming.try_recv().unwrap();
        worker.toggle();
        let write = incoming.try_recv().unwrap();
        assert_eq!(write.1, Operation::Write(true));
        worker.refresh();
        worker.toggle();
        assert!(incoming.try_recv().is_err());
        outgoing.send((read, Ok(false))).unwrap();
        assert_eq!(worker.poll(), None);
        assert_eq!(worker.state(), State::Applying);

        outgoing.send((write, Ok(true))).unwrap();
        assert_eq!(worker.poll(), None);
        assert_eq!(worker.state(), State::Ready(true));

        worker.toggle();
        let disable = incoming.try_recv().unwrap();
        outgoing
            .send((disable, Err("write failed".into())))
            .unwrap();
        assert_eq!(worker.poll().as_deref(), Some("write failed"));
        assert_eq!(worker.state(), State::Loading);
        let retry = incoming.try_recv().unwrap();
        assert_eq!(retry.1, Operation::Read);
        outgoing.send((retry, Err("read failed".into()))).unwrap();
        assert_eq!(worker.poll(), None);
        assert_eq!(worker.state(), State::Unavailable);
        worker.refresh();
        assert_eq!(incoming.try_recv().unwrap().1, Operation::Read);
    }
}
