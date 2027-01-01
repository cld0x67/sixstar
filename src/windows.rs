//! The Windows calls the engine needs and std does not make: the graphics cards' answers through
//! DXGI and Direct3D 12, a process created inside a job that ends with the launcher, a program run
//! with administrator rights, whether Steam runs, when a file came to its name, a move that never
//! replaces, opening an address in the browser, the pipe a second start asks through, and a few of
//! Windows' own settings. Everything here sits behind safe functions; each `unsafe` block holds one
//! call, with what keeps it sound beside it.

#![expect(
    unsafe_code,
    reason = "the one module of the crate that calls Windows directly; each block says why it is sound"
)]

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString, c_void};
use std::future::poll_fn;
use std::io::{self, Cursor, Read, Write};
use std::iter;
use std::marker::PhantomData;
use std::mem::{self, size_of, size_of_val};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::pin::Pin;
use std::process;
use std::ptr;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use tokio::runtime::{self, Runtime};
use tokio::task::{AbortHandle, JoinHandle, yield_now};
use tokio::time::timeout;
use windows::Win32::Foundation::{
    DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA,
    ERROR_NO_MORE_FILES, ERROR_NO_MORE_ITEMS, ERROR_PIPE_BUSY, ERROR_SUCCESS, FILETIME, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT, WIN32_ERROR,
};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::{
    D3D_SHADER_MODEL_6_6, D3D12_FEATURE, D3D12_FEATURE_ARCHITECTURE, D3D12_FEATURE_D3D12_OPTIONS3,
    D3D12_FEATURE_D3D12_OPTIONS5, D3D12_FEATURE_D3D12_OPTIONS7, D3D12_FEATURE_D3D12_OPTIONS16,
    D3D12_FEATURE_DATA_ARCHITECTURE, D3D12_FEATURE_DATA_D3D12_OPTIONS3,
    D3D12_FEATURE_DATA_D3D12_OPTIONS5, D3D12_FEATURE_DATA_D3D12_OPTIONS7,
    D3D12_FEATURE_DATA_D3D12_OPTIONS16, D3D12_FEATURE_DATA_SHADER_MODEL,
    D3D12_FEATURE_SHADER_MODEL, D3D12CreateDevice, ID3D12Device,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_REMOTE, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND,
    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIFactory6,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
use windows::Win32::Security::{
    ACL, ACL_REVISION, AddAccessAllowedAce, EqualSid, GetFileSecurityW, GetLengthSid,
    GetSecurityDescriptorOwner, GetTokenInformation, InitializeAcl, InitializeSecurityDescriptor,
    IsValidSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
    SECURITY_DESCRIPTOR, SetSecurityDescriptorDacl, TOKEN_INFORMATION_CLASS, TOKEN_QUERY,
    TokenOwner, TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ALL_ACCESS, FILE_BASIC_INFO, FileBasicInfo, GetDriveTypeW, GetFileInformationByHandleEx,
    GetVolumeNameForVolumeMountPointW, MOVE_FILE_FLAGS, MoveFileExW,
};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, IBindCtx,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::IO::{CreateIoCompletionPort, GetQueuedCompletionStatus, OVERLAPPED};
use windows::Win32::System::JobObjects::{
    CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_ASSOCIATE_COMPLETION_PORT,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectAssociateCompletionPortInformation, JobObjectBasicAccountingInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject,
};
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_ROUTINE_FLAGS, RRF_RT_REG_BINARY,
    RRF_RT_REG_DWORD, RRF_RT_REG_MULTI_SZ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
    RegOpenKeyExW,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::SystemInformation::{
    GetLogicalProcessorInformation, GetSystemDirectoryW, GlobalMemoryStatusEx, MEMORYSTATUSEX,
    RelationProcessorCore, SYSTEM_LOGICAL_PROCESSOR_INFORMATION,
};
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetExitCodeProcess, GetProcessTimes,
    InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess, OpenProcessToken,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST, PROCESS_INFORMATION,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW,
    UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    BHID_Transfer, FOLDERID_RecycleBinFolder, IShellItem, ITransferSource, KF_FLAG_DEFAULT,
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHCreateItemFromParsingName,
    SHELLEXECUTEINFOW, SHGetKnownFolderItem, SHQUERYRBINFO, SHQueryRecycleBinW, SIGDN_FILESYSPATH,
    ShellExecuteExW, TSF_NORMAL,
};
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
use windows::core::{BOOL, HRESULT, Interface, PCWSTR, PWSTR};

/// The messages a job posts to its completion port (`winnt.h`), of which the engine reads these.
const NEW_PROCESS: u32 = 6;
const ACTIVE_PROCESS_ZERO: u32 = 4;
/// The exit code of every process a stop ends.
const STOPPED: u32 = 1;
/// `SW_HIDE` (`winuser.h`): the elevated program shows no window of its own.
const HIDDEN: i32 = 0;
/// `SW_SHOWNORMAL` (`winuser.h`): the browser shows its window as it usually does.
const SHOWNORMAL: i32 = 1;
/// `GetQueuedCompletionStatus` waits forever on this many milliseconds, so a long wait stops short
/// of it.
const LONGEST_WAIT: u32 = u32::MAX - 1;
/// Windows counts a file's times in ticks of 100 ns from the start of 1601.
const TICKS_PER_SECOND: u64 = 10_000_000;
const FROM_1601_TO_1970: Duration = Duration::from_hours(134_774 * 24);
/// The length, its NUL included, from which std puts `\\?\` before its own paths: while
/// Windows' long paths are off it takes no path of 260 units, and refuses a new folder's at 248.
const LONG_PATH: usize = 248;

/// A job that ends every process in it when its last handle closes: when the launcher ends, even by
/// a kill, so do they. Its port tells of each process that joins it and of the moment it is empty.
#[derive(Debug)]
pub(crate) struct Job {
    job: OwnedHandle,
    port: OwnedHandle,
}

/// What a job's port said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Message {
    /// A process joined, with its id.
    Started(u32),
    /// The last process of the job ended.
    Empty,
    Other,
}

/// A program to start in a [`Job`]: it inherits these three handles and no other.
#[derive(Debug)]
pub(crate) struct Command<'a> {
    pub(crate) program: &'a Path,
    pub(crate) arguments: &'a [OsString],
    /// The whole environment of the new process; `None` passes the launcher's own on.
    pub(crate) environment: Option<&'a [(OsString, OsString)]>,
    /// `None` keeps the launcher's working folder.
    pub(crate) folder: Option<&'a Path>,
    pub(crate) input: BorrowedHandle<'a>,
    pub(crate) output: BorrowedHandle<'a>,
    pub(crate) errors: BorrowedHandle<'a>,
}

/// A process, held open so that its id stays its own and its exit code stays readable.
#[derive(Debug)]
pub(crate) struct Process {
    handle: OwnedHandle,
    id: u32,
}

impl Job {
    /// # Errors
    ///
    /// When Windows refuses the job or its port.
    pub(crate) fn new() -> io::Result<Self> {
        // SAFETY: no security attributes and no name: a new job of this process alone.
        let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }?;
        // SAFETY: `job` was just created and nothing else holds it.
        let job = unsafe { own(job) };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the structure this class reads, with its own size, alive for the call.
        unsafe {
            SetInformationJobObject(
                handle(&job),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast::<c_void>(),
                size_u32::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>(),
            )
        }?;
        // SAFETY: a new port that belongs to no file, served by one thread.
        let port = unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, None, 0, 1) }?;
        // SAFETY: `port` was just created and nothing else holds it.
        let port = unsafe { own(port) };
        let association = JOBOBJECT_ASSOCIATE_COMPLETION_PORT {
            CompletionKey: job.as_raw_handle(),
            CompletionPort: handle(&port),
        };
        // SAFETY: the structure this class reads, with its own size, alive for the call; the port
        // lives as long as the job in `Self`.
        unsafe {
            SetInformationJobObject(
                handle(&job),
                JobObjectAssociateCompletionPortInformation,
                (&raw const association).cast::<c_void>(),
                size_u32::<JOBOBJECT_ASSOCIATE_COMPLETION_PORT>(),
            )
        }?;
        Ok(Self { job, port })
    }

    /// Starts `command` inside this job from its first instruction on, without a console window:
    /// there is no moment in which it or a process it starts is outside the job.
    ///
    /// # Errors
    ///
    /// When a string holds a NUL, or Windows cannot start the program.
    pub(crate) fn start(&self, command: &Command<'_>) -> io::Result<Process> {
        let program = wide(command.program.as_os_str())?;
        let mut line = command_line(command.program.as_os_str(), command.arguments)?;
        let environment = command.environment.map(environment_block).transpose()?;
        let folder = command
            .folder
            .map(|folder| wide(folder.as_os_str()))
            .transpose()?;
        let input = inheritable(command.input)?;
        let output = inheritable(command.output)?;
        let errors = inheritable(command.errors)?;
        let inherited = [handle(&input), handle(&output), handle(&errors)];
        let jobs = [handle(&self.job)];
        let mut attributes = Attributes::new(2)?;
        attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &inherited)?;
        attributes.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
        let info = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: size_u32::<STARTUPINFOEXW>(),
                dwFlags: STARTF_USESTDHANDLES,
                hStdInput: inherited[0],
                hStdOutput: inherited[1],
                hStdError: inherited[2],
                ..STARTUPINFOW::default()
            },
            lpAttributeList: attributes.list(),
        };
        let mut created = PROCESS_INFORMATION::default();
        // SAFETY: every string is NUL-terminated and lives for the call, the command line in a
        // buffer Windows may write; the attribute list and the values it points at live until
        // `attributes` drops after the call; `created` receives the new handles.
        unsafe {
            CreateProcessW(
                PCWSTR(program.as_ptr()),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                true,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                environment
                    .as_ref()
                    .map(|block| block.as_ptr().cast::<c_void>()),
                folder
                    .as_ref()
                    .map_or(PCWSTR::null(), |folder| PCWSTR(folder.as_ptr())),
                &raw const info.StartupInfo,
                &raw mut created,
            )
        }?;
        // SAFETY: the thread handle is new and handed to the caller alone.
        drop(unsafe { own(created.hThread) });
        Ok(Process {
            // SAFETY: the process handle is new and handed to the caller alone.
            handle: unsafe { own(created.hProcess) },
            id: created.dwProcessId,
        })
    }

    /// The next message of the job, waiting `wait` at most for one; `None` when none came.
    ///
    /// # Errors
    ///
    /// When the port cannot be read.
    pub(crate) fn next(&self, wait: Duration) -> io::Result<Option<Message>> {
        let mut code = 0_u32;
        let mut key = 0_usize;
        let mut overlapped: *mut OVERLAPPED = ptr::null_mut();
        let millis =
            u32::try_from(wait.as_millis()).map_or(LONGEST_WAIT, |millis| millis.min(LONGEST_WAIT));
        // SAFETY: the port is open for as long as `self`; the three out-values are locals.
        let got = unsafe {
            GetQueuedCompletionStatus(
                handle(&self.port),
                &raw mut code,
                &raw mut key,
                &raw mut overlapped,
                millis,
            )
        };
        match got {
            Ok(()) => {}
            Err(error) if error.code() == HRESULT::from_win32(WAIT_TIMEOUT.0) => return Ok(None),
            Err(error) => return Err(error.into()),
        }
        // A job's message carries the process's id in place of the pointer.
        let id = u32::try_from(overlapped.addr()).unwrap_or(0);
        Ok(Some(match code {
            NEW_PROCESS => Message::Started(id),
            ACTIVE_PROCESS_ZERO => Message::Empty,
            _ => Message::Other,
        }))
    }

    /// The processes in the job now.
    ///
    /// # Errors
    ///
    /// When Windows does not say.
    pub(crate) fn active_processes(&self) -> io::Result<u32> {
        Ok(self.accounting()?.ActiveProcesses)
    }

    /// The processor time of every process the job ever held.
    ///
    /// # Errors
    ///
    /// When Windows does not say.
    pub(crate) fn processor_time(&self) -> io::Result<Duration> {
        let accounting = self.accounting()?;
        let ticks = accounting
            .TotalUserTime
            .saturating_add(accounting.TotalKernelTime);
        // Counted in 100 ns.
        Ok(Duration::from_nanos(
            u64::try_from(ticks).unwrap_or(0).saturating_mul(100),
        ))
    }

    /// Ends every process in the job.
    ///
    /// # Errors
    ///
    /// When Windows refuses.
    pub(crate) fn terminate(&self) -> io::Result<()> {
        // SAFETY: the job is open for as long as `self`.
        unsafe { TerminateJobObject(handle(&self.job), STOPPED) }?;
        Ok(())
    }

    fn accounting(&self) -> io::Result<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION> {
        let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: the structure this class fills, with its own size, alive for the call.
        unsafe {
            QueryInformationJobObject(
                Some(handle(&self.job)),
                JobObjectBasicAccountingInformation,
                (&raw mut accounting).cast::<c_void>(),
                size_u32::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>(),
                None,
            )
        }?;
        Ok(accounting)
    }
}

impl Process {
    /// Opens the process with this id to read its end.
    ///
    /// # Errors
    ///
    /// When it has ended and is gone, or Windows refuses.
    pub(crate) fn open(id: u32) -> io::Result<Self> {
        // SAFETY: asks for a new handle of the rights to wait and to read the exit code.
        let opened = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                id,
            )
        }?;
        Ok(Self {
            // SAFETY: the handle is new and ours alone.
            handle: unsafe { own(opened) },
            id,
        })
    }

    pub(crate) fn id(&self) -> u32 {
        self.id
    }

    /// The file this process runs, as Windows names it.
    ///
    /// # Errors
    ///
    /// When Windows does not say.
    pub(crate) fn image(&self) -> io::Result<PathBuf> {
        // A Win32 image path holds at most `MAX_PATH` (260) characters.
        let mut name = [0_u16; 1024];
        let mut size = u32::try_from(name.len()).unwrap_or(u32::MAX);
        // SAFETY: the handle is open for as long as `self`; `name` holds `size` UTF-16 units for
        // Windows to write, and `size` is updated to the count it wrote.
        unsafe {
            QueryFullProcessImageNameW(
                handle(&self.handle),
                PROCESS_NAME_WIN32,
                PWSTR(name.as_mut_ptr()),
                &raw mut size,
            )
        }?;
        let written = usize::try_from(size).unwrap_or(name.len()).min(name.len());
        Ok(PathBuf::from(OsString::from_wide(&name[..written])))
    }

    pub(crate) fn has_ended(&self) -> bool {
        self.wait(Duration::ZERO)
    }

    /// # Errors
    ///
    /// When Windows does not say.
    pub(crate) fn exit_code(&self) -> io::Result<u32> {
        let mut code = 0_u32;
        // SAFETY: the handle is open for as long as `self`; `code` is a local.
        unsafe { GetExitCodeProcess(handle(&self.handle), &raw mut code) }?;
        Ok(code)
    }

    /// When the process ended, in Windows' ticks of 100 ns.
    ///
    /// # Errors
    ///
    /// When Windows does not say.
    pub(crate) fn exit_time(&self) -> io::Result<u64> {
        let mut times = [FILETIME::default(); 4];
        let [created, ended, kernel, user] = &mut times;
        // SAFETY: the handle is open for as long as `self`; the four times are locals.
        unsafe {
            GetProcessTimes(
                handle(&self.handle),
                &raw mut *created,
                &raw mut *ended,
                &raw mut *kernel,
                &raw mut *user,
            )
        }?;
        Ok((u64::from(ended.dwHighDateTime) << 32) | u64::from(ended.dwLowDateTime))
    }

    /// Whether it ended within `patience`.
    pub(crate) fn wait(&self, patience: Duration) -> bool {
        let millis = u32::try_from(patience.as_millis())
            .map_or(LONGEST_WAIT, |millis| millis.min(LONGEST_WAIT));
        // SAFETY: the handle is open for as long as `self`.
        let waited = unsafe { WaitForSingleObject(handle(&self.handle), millis) };
        waited == WAIT_OBJECT_0
    }
}

/// What a graphics adapter says about itself, and what Direct3D 12 answers for it. `None` is an
/// answer Windows did not give.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Adapter {
    pub(crate) name: String,
    pub(crate) vendor: u32,
    /// Bytes of its own.
    pub(crate) video_memory: u64,
    pub(crate) software: bool,
    pub(crate) remote: bool,
    /// The user-mode driver's version, its four parts.
    pub(crate) driver: Option<[u16; 4]>,
    /// Whether it shares the processor's memory, as a card built into the processor does.
    pub(crate) unified_memory: Option<bool>,
    pub(crate) barycentrics: Option<bool>,
    /// `D3D12_MESH_SHADER_TIER`: 0 is none.
    pub(crate) mesh_shader_tier: Option<i32>,
    /// `D3D_SHADER_MODEL`, asked up to 6.6.
    pub(crate) shader_model: Option<i32>,
    /// `D3D12_RAYTRACING_TIER`: 0 is none, 10 is 1.0, 11 is 1.1.
    pub(crate) ray_tracing_tier: Option<i32>,
    /// `D3D12_FEATURE_D3D12_OPTIONS16.GPUUploadHeapSupported`: Resizable BAR / Smart Access
    /// Memory is on.
    pub(crate) rebar: Option<bool>,
    /// The driver's release day: the `DriverDateData` FILETIME of the display adapter's driver
    /// record, in the Windows device class key, or `None` where it cannot be matched.
    pub(crate) driver_date: Option<u64>,
}

/// Every adapter DXGI names, the one for high performance first where Windows can say.
///
/// # Errors
///
/// When DXGI cannot be asked at all.
pub(crate) fn adapters() -> io::Result<Vec<Adapter>> {
    // SAFETY: no argument; the factory comes back owned and is released on drop.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }?;
    let by_preference = factory.cast::<IDXGIFactory6>().ok();
    let mut adapters = Vec::new();
    for index in 0_u32.. {
        let found = match &by_preference {
            // SAFETY: an index past the last adapter answers `DXGI_ERROR_NOT_FOUND`.
            Some(factory) => unsafe {
                factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                    index,
                    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                )
            },
            // SAFETY: as above.
            None => unsafe { factory.EnumAdapters1(index) },
        };
        match found {
            Ok(adapter) => adapters.push(describe(&adapter)?),
            Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(adapters)
}

fn describe(adapter: &IDXGIAdapter1) -> io::Result<Adapter> {
    // SAFETY: a plain read of the adapter's description into a returned value.
    let description = unsafe { adapter.GetDesc1() }?;
    let name = description
        .Description
        .split(|&unit| unit == 0)
        .next()
        .map_or_else(String::new, String::from_utf16_lossy);
    let flag = |flag: i32| description.Flags & flag.cast_unsigned() != 0;
    // SAFETY: asks the user-mode driver's version; an adapter without one answers an error.
    let driver = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }
        .ok()
        .map(|version| {
            let [a, b, c, d, e, f, g, h] = version.to_be_bytes();
            [
                u16::from_be_bytes([a, b]),
                u16::from_be_bytes([c, d]),
                u16::from_be_bytes([e, f]),
                u16::from_be_bytes([g, h]),
            ]
        });
    let mut found = Adapter {
        name,
        vendor: description.VendorId,
        video_memory: u64::try_from(description.DedicatedVideoMemory).unwrap_or(u64::MAX),
        software: flag(DXGI_ADAPTER_FLAG_SOFTWARE.0),
        remote: flag(DXGI_ADAPTER_FLAG_REMOTE.0),
        driver,
        unified_memory: None,
        barycentrics: None,
        mesh_shader_tier: None,
        shader_model: None,
        ray_tracing_tier: None,
        rebar: None,
        driver_date: None,
    };
    if found.software || found.remote {
        return Ok(found);
    }
    found.driver_date = driver_release(description.VendorId, description.DeviceId, driver);
    let Some(device) = device(adapter) else {
        return Ok(found);
    };
    // SAFETY: each structure is the one its feature fills.
    found.unified_memory = unsafe {
        feature(
            &device,
            D3D12_FEATURE_ARCHITECTURE,
            D3D12_FEATURE_DATA_ARCHITECTURE::default(),
        )
    }
    .map(|answer| answer.UMA.as_bool());
    // SAFETY: as above.
    found.barycentrics = unsafe {
        feature(
            &device,
            D3D12_FEATURE_D3D12_OPTIONS3,
            D3D12_FEATURE_DATA_D3D12_OPTIONS3::default(),
        )
    }
    .map(|answer| answer.BarycentricsSupported.as_bool());
    // SAFETY: as above.
    found.mesh_shader_tier = unsafe {
        feature(
            &device,
            D3D12_FEATURE_D3D12_OPTIONS7,
            D3D12_FEATURE_DATA_D3D12_OPTIONS7::default(),
        )
    }
    .map(|answer| answer.MeshShaderTier.0);
    // SAFETY: as above; the runtime answers the highest model up to the one asked.
    found.shader_model = unsafe {
        feature(
            &device,
            D3D12_FEATURE_SHADER_MODEL,
            D3D12_FEATURE_DATA_SHADER_MODEL {
                HighestShaderModel: D3D_SHADER_MODEL_6_6,
            },
        )
    }
    .map(|answer| answer.HighestShaderModel.0);
    // SAFETY: as above.
    found.ray_tracing_tier = unsafe {
        feature(
            &device,
            D3D12_FEATURE_D3D12_OPTIONS5,
            D3D12_FEATURE_DATA_D3D12_OPTIONS5::default(),
        )
    }
    .map(|answer| answer.RaytracingTier.0);
    // SAFETY: as above; a runtime that does not know this feature answers an error, which is no
    // answer at all.
    found.rebar = unsafe {
        feature(
            &device,
            D3D12_FEATURE_D3D12_OPTIONS16,
            D3D12_FEATURE_DATA_D3D12_OPTIONS16::default(),
        )
    }
    .map(|answer| answer.GPUUploadHeapSupported.as_bool());
    Ok(found)
}

/// A Direct3D 12 device on the adapter, for its answers alone; `None` where Windows makes none.
fn device(adapter: &IDXGIAdapter1) -> Option<ID3D12Device> {
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: the adapter stays alive for the call; `device` receives a new reference, released on
    // drop.
    unsafe { D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_11_0, &raw mut device) }.ok()?;
    device
}

/// What `device` answers for `feature`, starting from `data`; `None` when it gives no answer.
///
/// # Safety
///
/// `T` is the structure Direct3D 12 fills for `feature`.
unsafe fn feature<T>(device: &ID3D12Device, feature: D3D12_FEATURE, mut data: T) -> Option<T> {
    let size = u32::try_from(size_of::<T>()).ok()?;
    // SAFETY: the caller pairs `T` with `feature`; `data` lives for the call, and Direct3D refuses
    // a size that is not the structure's own.
    unsafe { device.CheckFeatureSupport(feature, (&raw mut data).cast::<c_void>(), size) }.ok()?;
    Some(data)
}

/// Where a registry value lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hive {
    CurrentUser,
    LocalMachine,
}

/// A text value of the registry; `None` where the key or the value is not there.
///
/// # Errors
///
/// When it is there and cannot be read as text.
pub(crate) fn registry_text(hive: Hive, key: &str, name: &OsStr) -> io::Result<Option<OsString>> {
    let units = registry_value(hive, key, name, RRF_RT_REG_SZ)?;
    Ok(units.map(|units| {
        let text = units.split(|&unit| unit == 0).next().unwrap_or_default();
        OsString::from_wide(text)
    }))
}

/// A list of texts of the registry; `None` where the key or the value is not there.
///
/// # Errors
///
/// When it is there and cannot be read as a list of texts.
pub(crate) fn registry_texts(
    hive: Hive,
    key: &str,
    name: &OsStr,
) -> io::Result<Option<Vec<OsString>>> {
    let units = registry_value(hive, key, name, RRF_RT_REG_MULTI_SZ)?;
    Ok(units.map(|units| {
        units
            .split(|&unit| unit == 0)
            .filter(|text| !text.is_empty())
            .map(OsString::from_wide)
            .collect()
    }))
}

/// The Steam folders this computer's registry names, in the order they are asked: the user's own
/// value first, then the machine-wide ones.
pub(crate) fn steam_folders() -> Vec<PathBuf> {
    let value = |hive: Hive, key: &str, name: &str| {
        registry_text(hive, key, OsStr::new(name))
            .ok()
            .flatten()
            .filter(|text| !text.is_empty())
    };
    [
        (Hive::CurrentUser, r"Software\Valve\Steam", "SteamPath"),
        (
            Hive::LocalMachine,
            r"SOFTWARE\WOW6432Node\Valve\Steam",
            "InstallPath",
        ),
        (Hive::LocalMachine, r"SOFTWARE\Valve\Steam", "InstallPath"),
    ]
    .into_iter()
    .filter_map(|(hive, key, name)| value(hive, key, name))
    .map(|text| PathBuf::from(text.to_string_lossy().replace('/', "\\")))
    .collect()
}

/// Whether a process whose program is `steam.exe`, in any case, runs now.
///
/// # Errors
///
/// When Windows cannot take a snapshot of its processes or read it.
pub(crate) fn steam_running() -> io::Result<bool> {
    let mut processes = processes()?.into_iter();
    Ok(processes.any(|(_, name)| name.eq_ignore_ascii_case("steam.exe")))
}

/// The file of every running program that Windows names to this user.
///
/// # Errors
///
/// When Windows cannot take a snapshot of its processes or read it.
pub(crate) fn programs() -> io::Result<Vec<PathBuf>> {
    let processes = processes()?.into_iter();
    Ok(processes
        .filter_map(|(id, _)| Process::open(id).ok()?.image().ok())
        .collect())
}

/// Every running process: its id and its program's file name.
fn processes() -> io::Result<Vec<(u32, OsString)>> {
    // SAFETY: asks for a snapshot of every process; no handle is borrowed.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }?;
    // SAFETY: the snapshot is new and nothing else holds it.
    let snapshot = unsafe { own(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_u32::<PROCESSENTRY32W>(),
        ..PROCESSENTRY32W::default()
    };
    let mut found = Vec::new();
    // SAFETY: `entry` holds its own size and lives for the call.
    let mut next = unsafe { Process32FirstW(handle(&snapshot), &raw mut entry) };
    loop {
        match next {
            Ok(()) => {}
            Err(error) if error.code() == HRESULT::from_win32(ERROR_NO_MORE_FILES.0) => {
                return Ok(found);
            }
            Err(error) => return Err(error.into()),
        }
        let name = entry.szExeFile.split(|&unit| unit == 0).next();
        let name = OsString::from_wide(name.unwrap_or_default());
        found.push((entry.th32ProcessID, name));
        // SAFETY: as for the first entry; the snapshot and `entry` live for the call.
        next = unsafe { Process32NextW(handle(&snapshot), &raw mut entry) };
    }
}

/// A number of the registry; `None` where the key or the value is not there.
///
/// # Errors
///
/// When it is there and is no number.
pub(crate) fn registry_number(hive: Hive, key: &str, name: &OsStr) -> io::Result<Option<u32>> {
    let key = wide(OsStr::new(key))?;
    let name = wide(name)?;
    let mut number = 0_u32;
    let mut size = size_u32::<u32>();
    // SAFETY: both names are NUL-terminated and live for the call; `number` holds `size` bytes.
    let status = unsafe {
        RegGetValueW(
            root(hive),
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut number).cast::<c_void>()),
            Some(&raw mut size),
        )
    };
    match status {
        ERROR_SUCCESS => Ok(Some(number)),
        ERROR_FILE_NOT_FOUND => Ok(None),
        status => Err(win32_error(status)),
    }
}

fn registry_value(
    hive: Hive,
    key: &str,
    name: &OsStr,
    kind: REG_ROUTINE_FLAGS,
) -> io::Result<Option<Vec<u16>>> {
    let key = wide(OsStr::new(key))?;
    let name = wide(name)?;
    let mut size = 0_u32;
    // SAFETY: both names are NUL-terminated and live for the call; without a buffer Windows only
    // writes the size the value needs.
    let status = unsafe {
        RegGetValueW(
            root(hive),
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            kind,
            None,
            None,
            Some(&raw mut size),
        )
    };
    match status {
        ERROR_SUCCESS => {}
        ERROR_FILE_NOT_FOUND => return Ok(None),
        status => return Err(win32_error(status)),
    }
    // A value that grows between the two calls is asked again, with the size it then needs.
    loop {
        let mut units = vec![0_u16; usize::try_from(size).unwrap_or(0).div_ceil(2)];
        let mut filled = u32::try_from(units.len().saturating_mul(2)).unwrap_or(u32::MAX);
        // SAFETY: as above; `units` holds `filled` bytes.
        let status = unsafe {
            RegGetValueW(
                root(hive),
                PCWSTR(key.as_ptr()),
                PCWSTR(name.as_ptr()),
                kind,
                None,
                Some(units.as_mut_ptr().cast::<c_void>()),
                Some(&raw mut filled),
            )
        };
        match status {
            ERROR_SUCCESS => {
                units.truncate(usize::try_from(filled).unwrap_or(0) / 2);
                return Ok(Some(units));
            }
            ERROR_MORE_DATA => size = filled,
            ERROR_FILE_NOT_FOUND => return Ok(None),
            status => return Err(win32_error(status)),
        }
    }
}

fn root(hive: Hive) -> HKEY {
    match hive {
        Hive::CurrentUser => HKEY_CURRENT_USER,
        Hive::LocalMachine => HKEY_LOCAL_MACHINE,
    }
}

/// The raw bytes of a registry value; `None` where the key or the value is not there.
///
/// # Errors
///
/// When it is there and cannot be read.
pub(crate) fn registry_bytes(hive: Hive, key: &str, name: &OsStr) -> io::Result<Option<Vec<u8>>> {
    let key = wide(OsStr::new(key))?;
    let name = wide(name)?;
    let mut size = 0_u32;
    // SAFETY: both names are NUL-terminated and live for the call; without a buffer Windows only
    // writes the size the value needs.
    let status = unsafe {
        RegGetValueW(
            root(hive),
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&raw mut size),
        )
    };
    match status {
        ERROR_SUCCESS => {}
        ERROR_FILE_NOT_FOUND => return Ok(None),
        status => return Err(win32_error(status)),
    }
    // A value that grows between the two calls is asked again, with the size it then needs.
    loop {
        let mut bytes = vec![0_u8; usize::try_from(size).unwrap_or(0)];
        let mut filled = size;
        // SAFETY: as above; `bytes` holds `filled` bytes.
        let status = unsafe {
            RegGetValueW(
                root(hive),
                PCWSTR(key.as_ptr()),
                PCWSTR(name.as_ptr()),
                RRF_RT_REG_BINARY,
                None,
                Some(bytes.as_mut_ptr().cast::<c_void>()),
                Some(&raw mut filled),
            )
        };
        match status {
            ERROR_SUCCESS => {
                bytes.truncate(usize::try_from(filled).unwrap_or(0));
                return Ok(Some(bytes));
            }
            ERROR_MORE_DATA => size = filled,
            ERROR_FILE_NOT_FOUND => return Ok(None),
            status => return Err(win32_error(status)),
        }
    }
}

/// The setup class of display adapters, whose instances hold each driver's record (Microsoft's
/// `GUID_DEVCLASS_DISPLAY`).
const DISPLAY_CLASS: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

/// The `DriverDateData` FILETIME of the display adapter with these PCI ids and user-mode driver
/// version, from its display-class record: its `MatchingDeviceId` names the PCI id, its
/// `DriverVersion` the driver, and its `DriverDateData` the release day. `None` where no record
/// matches, where one has no date, or where the records disagree.
pub(crate) fn driver_release(vendor: u32, device: u32, driver: Option<[u16; 4]>) -> Option<u64> {
    let class = wide(OsStr::new(DISPLAY_CLASS)).ok()?;
    let mut opened = HKEY(ptr::null_mut());
    // SAFETY: `class` is NUL-terminated and lives for the call; `opened` receives the new key,
    // closed by `Key` on drop.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(class.as_ptr()),
            Some(0),
            KEY_READ,
            &raw mut opened,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let key = Key(opened);
    let wanted = format!("pci\\ven_{vendor:04x}&dev_{device:04x}");
    let mut dates = Vec::new();
    for index in 0_u32.. {
        let mut name = [0_u16; 256];
        let mut length = u32::try_from(name.len()).ok()?;
        // SAFETY: `key` is open for read while it lives; `name` holds `length` UTF-16 units for
        // Windows to write, and `length` receives the count it wrote.
        let status = unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &raw mut length,
                None,
                None,
                None,
                None,
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        if status != ERROR_SUCCESS {
            return None;
        }
        let subkey = String::from_utf16_lossy(&name[..usize::try_from(length).ok()?]);
        let path = format!("{DISPLAY_CLASS}\\{subkey}");
        let Some(id) = registry_text(Hive::LocalMachine, &path, OsStr::new("MatchingDeviceId"))
            .ok()
            .flatten()
        else {
            continue;
        };
        let id = id.to_string_lossy().to_ascii_lowercase();
        let matches_id = id
            .strip_prefix(&wanted)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('&'));
        if !matches_id {
            continue;
        }
        if let Some(wanted) = driver
            && let Ok(Some(found)) =
                registry_text(Hive::LocalMachine, &path, OsStr::new("DriverVersion"))
            && driver_version(&found) != Some(wanted)
        {
            continue;
        }
        let date = registry_bytes(Hive::LocalMachine, &path, OsStr::new("DriverDateData"))
            .ok()
            .flatten()
            .and_then(|bytes| <[u8; 8]>::try_from(bytes.as_slice()).ok())
            .map(u64::from_le_bytes);
        dates.push(date);
    }
    let date = dates.first()?.as_ref()?;
    dates
        .iter()
        .all(|other| other.as_ref() == Some(date))
        .then_some(*date)
}

/// A driver version as the device record writes it, `a.b.c.d`.
fn driver_version(found: &OsStr) -> Option<[u16; 4]> {
    let text = found.to_str()?;
    let mut parts = text.trim().split('.');
    let one = |part: &str| part.trim().parse::<u16>().ok();
    let version = [
        one(parts.next()?)?,
        one(parts.next()?)?,
        one(parts.next()?)?,
        one(parts.next()?)?,
    ];
    parts.next().is_none().then_some(version)
}

/// An opened registry key, closed on drop.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key was opened by `RegOpenKeyExW` and nothing else closes it.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// Whether the file at `path` is owned by this account: the owner SID is this process's user SID,
/// or the default owner of its token (the Administrators group of an elevated administrator).
/// `None` when the system does not tell.
pub(crate) fn file_owner_is_self(path: &Path) -> Option<bool> {
    let name = wide(path.as_os_str()).ok()?;
    let owner = file_owner_sid(&name)?;
    let (user, default_owner) = token_sids(process::id())?;
    Some(sid_matches(&owner, &user) || sid_matches(&owner, &default_owner))
}

/// The owner SID of the file with the wide name `name`, copied out as it came.
fn file_owner_sid(name: &[u16]) -> Option<Vec<u64>> {
    let mut needed = 0_u32;
    // SAFETY: the name is NUL-terminated and lives for the call; without a buffer Windows writes
    // only the size the security descriptor needs.
    let _ = unsafe {
        GetFileSecurityW(
            PCWSTR(name.as_ptr()),
            OWNER_SECURITY_INFORMATION.0,
            None,
            0,
            &raw mut needed,
        )
    };
    if needed == 0 {
        return None;
    }
    let mut buffer = vec![0_u64; usize::try_from(needed).ok()?.div_ceil(8)];
    let mut filled = needed;
    // SAFETY: `buffer` holds `needed` bytes; the name is NUL-terminated and lives for the call.
    let got = unsafe {
        GetFileSecurityW(
            PCWSTR(name.as_ptr()),
            OWNER_SECURITY_INFORMATION.0,
            Some(PSECURITY_DESCRIPTOR(buffer.as_mut_ptr().cast())),
            needed,
            &raw mut filled,
        )
    };
    if !got.as_bool() {
        return None;
    }
    let descriptor = PSECURITY_DESCRIPTOR(buffer.as_ptr().cast_mut().cast());
    let mut owner = PSID(ptr::null_mut());
    let mut defaulted = BOOL(0);
    // SAFETY: `descriptor` holds the security descriptor just obtained; `owner` receives its
    // owner SID.
    unsafe { GetSecurityDescriptorOwner(descriptor, &raw mut owner, &raw mut defaulted) }.ok()?;
    sid_copy(owner)
}

/// The user and default-owner SIDs of the token of the process `id`, copied out as they came.
fn token_sids(id: u32) -> Option<(Vec<u64>, Vec<u64>)> {
    let mut token = HANDLE::default();
    let process = Process::open(id).ok()?;
    // SAFETY: `token` receives a new handle to the token of `process`, opened for query.
    unsafe { OpenProcessToken(handle(&process.handle), TOKEN_QUERY, &raw mut token) }.ok()?;
    // SAFETY: the token handle was just opened and nothing else closes it.
    let token = unsafe { own(token) };
    let token = handle(&token);
    Some((token_sid(token, TokenUser)?, token_sid(token, TokenOwner)?))
}

/// The SID of the token's `class` information, copied out as it came.
fn token_sid(token: HANDLE, class: TOKEN_INFORMATION_CLASS) -> Option<Vec<u64>> {
    let mut needed = 0_u32;
    // SAFETY: the token is open for query; without a buffer Windows writes only the size needed.
    drop(unsafe { GetTokenInformation(token, class, None, 0, &raw mut needed) });
    if needed == 0 {
        return None;
    }
    let mut buffer = vec![0_u64; usize::try_from(needed).ok()?.div_ceil(8)];
    // SAFETY: `buffer` holds `needed` bytes; the token is open for query.
    unsafe {
        GetTokenInformation(
            token,
            class,
            Some(buffer.as_mut_ptr().cast::<c_void>()),
            needed,
            &raw mut needed,
        )
    }
    .ok()?;
    // SAFETY: Windows filled a TOKEN_USER or TOKEN_OWNER at the start of `buffer`, aligned to a
    // pointer by `u64`; both begin with the SID pointer.
    let sid = unsafe { *buffer.as_ptr().cast::<PSID>() };
    sid_copy(sid)
}

/// A copy of the valid SID `sid`, in `u64` words so that it stays aligned for the system's calls.
fn sid_copy(sid: PSID) -> Option<Vec<u64>> {
    // SAFETY: the caller hands in a SID pointer to a structure or descriptor that lives here.
    if !unsafe { IsValidSid(sid) }.as_bool() {
        return None;
    }
    // SAFETY: `sid` is valid, so its length can be asked.
    let length = usize::try_from(unsafe { GetLengthSid(sid) }).ok()?;
    let mut copy = vec![0_u64; length.div_ceil(8)];
    // SAFETY: `copy` holds at least `length` bytes and `sid` points to `length` bytes of a valid
    // SID; the two do not overlap.
    unsafe { ptr::copy_nonoverlapping(sid.0.cast::<u8>(), copy.as_mut_ptr().cast::<u8>(), length) };
    Some(copy)
}

/// Whether two SIDs copied by `sid_copy` are the same account or group.
fn sid_matches(left: &[u64], right: &[u64]) -> bool {
    // SAFETY: both are copies of valid SIDs, aligned by `u64` and alive for the call.
    unsafe {
        EqualSid(
            PSID(left.as_ptr().cast_mut().cast()),
            PSID(right.as_ptr().cast_mut().cast()),
        )
    }
    .is_ok()
}

/// When what `file` opened last changed, a move to another name included; `None` where its file
/// system keeps no such time.
pub(crate) fn change_time(file: BorrowedHandle<'_>) -> io::Result<Option<SystemTime>> {
    let mut found = FILE_BASIC_INFO::default();
    // SAFETY: the handle is open for its borrow; Windows writes one `FILE_BASIC_INFO`, whose size
    // it is given, into the local.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileBasicInfo,
            (&raw mut found).cast::<c_void>(),
            size_u32::<FILE_BASIC_INFO>(),
        )
    }?;
    let ticks = u64::try_from(found.ChangeTime).unwrap_or(0);
    if ticks == 0 {
        return Ok(None);
    }
    let since_1601 = Duration::from_secs(ticks / TICKS_PER_SECOND)
        .saturating_add(Duration::from_nanos(ticks % TICKS_PER_SECOND * 100));
    Ok(UNIX_EPOCH
        .checked_sub(FROM_1601_TO_1970)
        .and_then(|start| start.checked_add(since_1601)))
}

/// Gives the file `from` the name `to` on the same drive, in one step.
///
/// # Errors
///
/// `AlreadyExists` when something has that name, which stays, and whatever else Windows refuses.
pub(crate) fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    let from = wide_path(from)?;
    let to = wide_path(to)?;
    // SAFETY: both names are NUL-terminated and live for the call. Without a flag Windows neither
    // replaces a file nor copies one to another drive.
    let moved = unsafe {
        MoveFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            MOVE_FILE_FLAGS::default(),
        )
    };
    // std tells what an error is by the code within the `HRESULT`.
    moved.map_err(|error| match WIN32_ERROR::from_error(&error) {
        Some(code) => win32_error(code),
        None => error.into(),
    })
}

/// Moves `path` into the Recycle Bin and answers where it lies there.
///
/// Never through the shell's own delete, `IFileOperation`: what is too large for the bin it deletes
/// for good and calls that a success, or asks about in a window. `RecycleItem` leaves such an item
/// where it is (<https://github.com/Byron/trash-rs/pull/168> measured both).
///
/// # Errors
///
/// When the bin is off or too small for the item, and whatever else Windows refuses.
pub(crate) fn recycle(path: &Path) -> io::Result<PathBuf> {
    let _com = Com::enter();
    let units = wide_path(path)?;
    // SAFETY: `units` is NUL-terminated and lives for the call.
    let item: IShellItem =
        unsafe { SHCreateItemFromParsingName(PCWSTR(units.as_ptr()), None::<&IBindCtx>) }?;
    // SAFETY: the id is a constant; no token asks for the calling user's bin.
    let bin: IShellItem =
        unsafe { SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None) }?;
    // SAFETY: the item is live.
    let folder = unsafe { item.GetParent() }?;
    // SAFETY: the folder is live, and the handler's id is a constant.
    let source: ITransferSource =
        unsafe { folder.BindToHandler(None::<&IBindCtx>, &BHID_Transfer) }?;
    // SAFETY: the source, the item and the bin are live.
    let recycled = unsafe { source.RecycleItem(&item, &bin, TSF_NORMAL.0.cast_unsigned()) }?;
    // SAFETY: the recycled item is live.
    let name = unsafe { recycled.GetDisplayName(SIGDN_FILESYSPATH) }?;
    // SAFETY: Windows answered a NUL-terminated string, which is freed only below.
    let place = PathBuf::from(OsString::from_wide(unsafe { name.as_wide() }));
    // SAFETY: the string is this call's to free, and nothing borrows it any more.
    unsafe { CoTaskMemFree(Some(name.as_ptr().cast::<c_void>())) };
    Ok(place)
}

/// How many bytes the Recycle Bin of the drive of `path` takes before it deletes its oldest items
/// for good to make room: none where it is off or where the drive is no fixed one.
pub(crate) fn recycle_room(path: &Path) -> u64 {
    let (Some(root), Some(key)) = (drive_root(path), bin_key(path)) else {
        return 0;
    };
    let number = |name: &str| registry_number(Hive::CurrentUser, &key, OsStr::new(name));
    let off = !matches!(number("NukeOnDelete"), Ok(None | Some(0)));
    // `GetDriveTypeW` answers 3 for a fixed drive.
    if off || drive_kind(path) != 3 {
        return 0;
    }
    let most = match number("MaxCapacity") {
        Ok(Some(megabytes)) => u64::from(megabytes) << 20,
        // Nobody set it yet: a cautious guess at the share of the drive Windows gives by itself.
        _ => fs4::total_space(OsString::from_wide(&root[..3])).unwrap_or(0) / 20,
    };
    let mut held = SHQUERYRBINFO {
        cbSize: size_u32::<SHQUERYRBINFO>(),
        ..SHQUERYRBINFO::default()
    };
    // SAFETY: `root` is NUL-terminated, and `held` holds its own size; both live for the call. A
    // drive without a bin yet is an error that leaves `held` empty.
    drop(unsafe { SHQueryRecycleBinW(PCWSTR(root.as_ptr()), &raw mut held) });
    most.saturating_sub(u64::try_from(held.i64Size).unwrap_or(u64::MAX))
}

/// The registry key that the bin's own dialog writes the settings for the drive of `path` into.
fn bin_key(path: &Path) -> Option<String> {
    let root = drive_root(path)?;
    // `\\?\Volume{<36 characters>}\` and its NUL.
    let mut volume = [0_u16; 50];
    // SAFETY: `root` is NUL-terminated; Windows writes at most the length of `volume`.
    unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(root.as_ptr()), &mut volume) }.ok()?;
    let volume = String::from_utf16_lossy(&volume);
    let id = volume.split(['{', '}']).nth(1)?;
    Some(format!(
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{{{id}}}"
    ))
}

/// Makes a file of `bytes` at `path` that takes next to nothing of the drive.
#[cfg(test)]
pub(crate) fn sparse_file(path: &Path, bytes: u64) {
    let file = std::fs::File::create(path).expect("the file");
    let mut mark = process::Command::new("fsutil");
    mark.args(["sparse", "setflag"]).arg(path);
    assert!(mark.status().expect("run fsutil").success());
    file.set_len(bytes).expect("its length");
}

/// `path` made absolute and given a NUL, behind `\\?\` (or `\\?\UNC\`) when it reaches
/// `LONG_PATH` units, as std's own calls get: without it Windows refuses paths past 260 units
/// while its long paths are off.
fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    let path = std::path::absolute(path)?;
    let mut units = wide(path.as_os_str())?;
    if units.len() < LONG_PATH {
        return Ok(units);
    }
    let Some(Component::Prefix(start)) = path.components().next() else {
        return Ok(units);
    };
    let (prefix, replaced) = match start.kind() {
        Prefix::Disk(_) => (r"\\?\", 0),
        Prefix::UNC(..) => (r"\\?\UNC\", 2),
        Prefix::Verbatim(_)
        | Prefix::VerbatimUNC(..)
        | Prefix::VerbatimDisk(_)
        | Prefix::DeviceNS(_) => return Ok(units),
    };
    drop(units.splice(..replaced, prefix.encode_utf16()));
    Ok(units)
}

/// How a program run with administrator rights ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Elevated {
    /// It ran, and ended with this exit code.
    Ended(u32),
    /// The person said no to Windows' prompt.
    Declined,
}

/// Runs `program` with `parameters` after Windows' prompt for administrator rights, and waits
/// `patience` at most for it to end.
///
/// # Errors
///
/// When Windows cannot run it, or it is still running after `patience`.
pub(crate) fn run_elevated(
    program: &Path,
    parameters: &OsStr,
    patience: Duration,
) -> io::Result<Elevated> {
    let verb = wide(OsStr::new("runas"))?;
    let file = wide(program.as_os_str())?;
    let parameters = wide(parameters)?;
    let folder = program
        .parent()
        .map(|folder| wide(folder.as_os_str()))
        .transpose()?;
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_u32::<SHELLEXECUTEINFOW>(),
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        lpDirectory: folder
            .as_ref()
            .map_or(PCWSTR::null(), |folder| PCWSTR(folder.as_ptr())),
        nShow: HIDDEN,
        ..SHELLEXECUTEINFOW::default()
    };
    // The shell may hand the verb to an extension, which needs COM on the calling thread.
    let _com = Com::enter();
    // SAFETY: `info` and every string it points at live for the call.
    match unsafe { ShellExecuteExW(&raw mut info) } {
        Ok(()) => {}
        Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => {
            return Ok(Elevated::Declined);
        }
        Err(error) => return Err(error.into()),
    }
    if info.hProcess.is_invalid() {
        return Err(io::Error::other("Windows started no process to wait for"));
    }
    let process = Process {
        // SAFETY: `SEE_MASK_NOCLOSEPROCESS` hands the new process's handle to the caller alone.
        handle: unsafe { own(info.hProcess) },
        id: 0,
    };
    if !process.wait(patience) {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!(
                "the elevated program still runs after {} s",
                patience.as_secs()
            ),
        ));
    }
    Ok(Elevated::Ended(process.exit_code()?))
}

/// Opens `address` in the person's browser through the shell's own `open`, which takes the
/// address as one value and never through a command line.
pub(crate) fn open_address(address: &str) -> io::Result<()> {
    let verb = wide(OsStr::new("open"))?;
    let file = wide(OsStr::new(address))?;
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_u32::<SHELLEXECUTEINFOW>(),
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SHOWNORMAL,
        ..SHELLEXECUTEINFOW::default()
    };
    // The shell may hand the verb to a handler, which needs COM on the calling thread.
    let _com = Com::enter();
    // SAFETY: `info` and every string it points at live for the call.
    match unsafe { ShellExecuteExW(&raw mut info) } {
        Ok(()) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// The free part of the monitor `hmonitor` names, in physical pixels: the monitor's rectangle
/// without the taskbar or any other app bar, as Windows' `GetMonitorInfoW` gives its work area,
/// the left, top, width and height.
pub(crate) fn work_area(hmonitor: isize) -> Option<(i32, i32, u32, u32)> {
    let mut info = MONITORINFO {
        cbSize: size_u32::<MONITORINFO>(),
        ..MONITORINFO::default()
    };
    // SAFETY: `hmonitor` is the monitor handle the caller was given; `info` is a local with its
    // own size in `cbSize`, and Windows writes the monitor's rectangles into it.
    let got = unsafe {
        GetMonitorInfoW(
            HMONITOR(ptr::without_provenance_mut(hmonitor as usize)),
            &raw mut info,
        )
    };
    if !got.as_bool() {
        return None;
    }
    let work = info.rcWork;
    let width = u32::try_from(work.right.checked_sub(work.left)?).ok()?;
    let height = u32::try_from(work.bottom.checked_sub(work.top)?).ok()?;
    Some((work.left, work.top, width, height))
}

/// The computer's memory, as `GlobalMemoryStatusEx` gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Memory {
    /// Total physical memory (RAM), in bytes.
    pub(crate) total: u64,
    /// The most this process can still commit, in bytes: memory and page file together, less what
    /// is committed now.
    pub(crate) commit_available: u64,
}

/// The computer's memory.
pub(crate) fn memory() -> Option<Memory> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_u32::<MEMORYSTATUSEX>(),
        ..MEMORYSTATUSEX::default()
    };
    // SAFETY: `status` is a local with its own size in `dwLength`.
    unsafe { GlobalMemoryStatusEx(&raw mut status) }.ok()?;
    Some(Memory {
        total: status.ullTotalPhys,
        commit_available: status.ullAvailPageFile,
    })
}

/// The processor's physical cores, as `GetLogicalProcessorInformation` counts them; `None` when
/// Windows gives no answer or names none.
pub(crate) fn physical_cores() -> Option<u32> {
    let mut length = 0_u32;
    // SAFETY: with no buffer Windows writes only the size the list needs, and answers an error
    // by design.
    drop(unsafe { GetLogicalProcessorInformation(None, &raw mut length) });
    let item = size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>();
    let bytes = usize::try_from(length).ok()?;
    if item == 0 || bytes == 0 {
        return None;
    }
    let mut entries =
        vec![SYSTEM_LOGICAL_PROCESSOR_INFORMATION::default(); bytes.div_ceil(item) + 1];
    // SAFETY: `entries` holds at least `length` bytes, and Windows writes at most that many into
    // it and reports how many it wrote in `length`.
    unsafe { GetLogicalProcessorInformation(Some(entries.as_mut_ptr()), &raw mut length) }.ok()?;
    let used = usize::try_from(length).ok()? / item;
    let cores = entries
        .iter()
        .take(used)
        .filter(|entry| entry.Relationship == RelationProcessorCore)
        .count();
    u32::try_from(cores).ok().filter(|cores| *cores > 0)
}

/// Windows' own folder of system files, `System32` of this process's kind.
pub(crate) fn system_folder() -> Option<PathBuf> {
    let mut units = vec![0_u16; 260];
    loop {
        // SAFETY: Windows writes at most the buffer's length, and answers the length it needs when
        // the buffer is too short.
        let length = unsafe { GetSystemDirectoryW(Some(&mut units)) };
        let length = usize::try_from(length).ok()?;
        match length {
            0 => return None,
            length if length < units.len() => {
                units.truncate(length);
                return Some(PathBuf::from(OsString::from_wide(&units)));
            }
            length => units.resize(length, 0),
        }
    }
}

/// Whether `path` lies on a local drive of this computer: a drive of its own and not a network
/// share. `GetDriveTypeW` answers 0 for an unknown kind, 1 for a drive without a root folder and
/// 4 for a remote one.
pub(crate) fn local_drive(path: &Path) -> bool {
    !matches!(drive_kind(path), 0 | 1 | 4)
}

fn drive_kind(path: &Path) -> u32 {
    let Some(root) = drive_root(path) else {
        return 0;
    };
    // SAFETY: `root` is a NUL-terminated UTF-16 string that outlives the call.
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }
}

/// The root of the drive `path` lies on, `C:\` and a NUL; `None` for a path without a drive.
fn drive_root(path: &Path) -> Option<[u16; 4]> {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return None;
    };
    Some([u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0])
}

/// COM on the calling thread for as long as it lives, where this call started it; a thread that
/// has COM already keeps it as it was.
struct Com {
    started: bool,
    /// COM is the thread's: `Com` stays on the thread that entered it.
    _thread: PhantomData<*const ()>,
}

impl Com {
    fn enter() -> Self {
        // SAFETY: no reserved pointer; a success is paired with `CoUninitialize` on drop.
        let started =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
                .is_ok();
        Self {
            started,
            _thread: PhantomData,
        }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.started {
            // SAFETY: pairs the `CoInitializeEx` of `enter` on this same thread, as `Com` is not
            // `Send`.
            unsafe { CoUninitialize() };
        }
    }
}

/// The attributes of one start: they point at values that must outlive it, which `'a` keeps.
struct Attributes<'a> {
    /// Pointer-aligned room for the list.
    memory: Vec<usize>,
    values: PhantomData<&'a [HANDLE]>,
}

impl<'a> Attributes<'a> {
    fn new(count: u32) -> io::Result<Self> {
        let mut size = 0_usize;
        // SAFETY: without a list Windows only writes the size a list of `count` attributes needs,
        // and answers an error of a too short buffer by design.
        let asked = unsafe { InitializeProcThreadAttributeList(None, count, None, &raw mut size) };
        if size == 0 {
            return Err(asked.err().map_or_else(
                || io::Error::other("Windows named no size for the attribute list"),
                io::Error::from,
            ));
        }
        let mut memory = vec![0_usize; size.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(memory.as_mut_ptr().cast::<c_void>());
        // SAFETY: `memory` holds `size` bytes, aligned for pointers; its buffer does not move when
        // the vector moves into `Self`, which deletes the list once on drop.
        unsafe { InitializeProcThreadAttributeList(Some(list), count, None, &raw mut size) }?;
        Ok(Self {
            memory,
            values: PhantomData,
        })
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        LPPROC_THREAD_ATTRIBUTE_LIST(self.memory.as_mut_ptr().cast::<c_void>())
    }

    /// Sets one attribute to `values`, which the list keeps only by address.
    fn set(&mut self, attribute: u32, values: &'a [HANDLE]) -> io::Result<()> {
        let list = self.list();
        // SAFETY: the list was made for two attributes, each set once; `values` outlives the list
        // through `'a`.
        unsafe {
            UpdateProcThreadAttribute(
                list,
                0,
                attribute as usize,
                Some(values.as_ptr().cast::<c_void>()),
                size_of_val(values),
                None,
                None,
            )
        }?;
        Ok(())
    }
}

impl Drop for Attributes<'_> {
    fn drop(&mut self) {
        let list = self.list();
        // SAFETY: the list was initialized in `new`, and is deleted once, here.
        unsafe { DeleteProcThreadAttributeList(list) };
    }
}

/// Takes ownership of a handle, which closes it on drop.
///
/// # Safety
///
/// `handle` is open and nothing else will close it.
unsafe fn own(handle: HANDLE) -> OwnedHandle {
    // SAFETY: the caller hands over the one reference that closes it.
    unsafe { OwnedHandle::from_raw_handle(handle.0) }
}

fn handle(owned: &OwnedHandle) -> HANDLE {
    HANDLE(owned.as_raw_handle())
}

/// A copy of `handle` that a started process may inherit, for one start: closed when dropped.
fn inheritable(handle: BorrowedHandle<'_>) -> io::Result<OwnedHandle> {
    // SAFETY: no argument; a pseudo handle of this process, which needs no closing.
    let this = unsafe { GetCurrentProcess() };
    let mut copy = HANDLE::default();
    // SAFETY: `handle` is open for its borrow; `copy` receives a new handle of this process.
    unsafe {
        DuplicateHandle(
            this,
            HANDLE(handle.as_raw_handle()),
            this,
            &raw mut copy,
            0,
            true,
            DUPLICATE_SAME_ACCESS,
        )
    }?;
    // SAFETY: `copy` was just made and nothing else holds it.
    Ok(unsafe { own(copy) })
}

fn size_u32<T>() -> u32 {
    u32::try_from(size_of::<T>()).expect("a Windows structure is far below 4 GiB")
}

fn win32_error(status: WIN32_ERROR) -> io::Error {
    io::Error::from_raw_os_error(i32::from_ne_bytes(status.0.to_ne_bytes()))
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("{what} holds a NUL"))
}

/// The text with a NUL after it.
fn wide(text: &OsStr) -> io::Result<Vec<u16>> {
    let mut units: Vec<u16> = text.encode_wide().collect();
    if units.contains(&0) {
        return Err(invalid("a name"));
    }
    units.push(0);
    Ok(units)
}

const SPACE: u16 = b' ' as u16;
const TAB: u16 = b'\t' as u16;
const NEW_LINE: u16 = b'\n' as u16;
const LINE_TAB: u16 = 0x0b;
const QUOTE: u16 = b'"' as u16;
const BACKSLASH: u16 = b'\\' as u16;
const EQUALS: u16 = b'=' as u16;

/// The command line that hands a program these arguments one by one, as Rust's and Microsoft's
/// C runtime split it again: no character is special but quotes, the backslashes before them and
/// white space.
fn command_line(program: &OsStr, arguments: &[OsString]) -> io::Result<Vec<u16>> {
    let mut line = vec![QUOTE];
    line.extend(program.encode_wide());
    line.push(QUOTE);
    for argument in arguments {
        line.push(SPACE);
        quote(&mut line, argument);
    }
    if line.contains(&0) {
        return Err(invalid("an argument"));
    }
    line.push(0);
    Ok(line)
}

fn quote(line: &mut Vec<u16>, argument: &OsStr) {
    let units: Vec<u16> = argument.encode_wide().collect();
    let plain = !units.is_empty()
        && !units
            .iter()
            .any(|unit| [SPACE, TAB, NEW_LINE, LINE_TAB, QUOTE].contains(unit));
    if plain {
        line.extend(units);
        return;
    }
    line.push(QUOTE);
    let mut backslashes = 0_usize;
    for unit in units {
        if unit == BACKSLASH {
            backslashes = backslashes.saturating_add(1);
        } else {
            if unit == QUOTE {
                line.extend(iter::repeat_n(BACKSLASH, backslashes.saturating_add(1)));
            }
            backslashes = 0;
        }
        line.push(unit);
    }
    // Before the closing quote every backslash is doubled, so that none of them escapes it.
    line.extend(iter::repeat_n(BACKSLASH, backslashes));
    line.push(QUOTE);
}

/// An environment block: `name=value` with a NUL after each, sorted by name without regard to case
/// as Windows keeps it, and one more NUL at the end.
fn environment_block(variables: &[(OsString, OsString)]) -> io::Result<Vec<u16>> {
    let upper = |unit: u16| {
        if (u16::from(b'a')..=u16::from(b'z')).contains(&unit) {
            unit - 32
        } else {
            unit
        }
    };
    let mut sorted: Vec<(Vec<u16>, Vec<u16>, Vec<u16>)> = variables
        .iter()
        .map(|(name, value)| {
            let name: Vec<u16> = name.encode_wide().collect();
            let key = name.iter().copied().map(upper).collect();
            (key, name, value.encode_wide().collect())
        })
        .collect();
    sorted.sort_by(|(a, ..), (b, ..)| a.cmp(b));
    let mut block = Vec::new();
    for (_, name, value) in sorted {
        // A name may begin with `=`, as Windows' own `=C:` does, and holds none after that.
        let bad_name = name.is_empty() || name.iter().skip(1).any(|&unit| unit == EQUALS);
        if bad_name || name.contains(&0) || value.contains(&0) {
            return Err(invalid("a variable"));
        }
        block.extend(name);
        block.push(EQUALS);
        block.extend(value);
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

/// Gives a program built without a console (a Windows subsystem program) the console of the shell
/// that started it, so its lines reach that console. A redirected standard handle stays as it is,
/// and with no parent console nothing changes.
pub fn attach_parent_console() {
    use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE,
        STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
    };
    use windows::core::PCWSTR;

    /// Whether this process has no usable standard handle of the kind `which`.
    fn invalid(which: STD_HANDLE) -> bool {
        // SAFETY: GetStdHandle only reads this process's standard handle; it dereferences nothing.
        unsafe { GetStdHandle(which) }.is_err()
    }

    if !invalid(STD_OUTPUT_HANDLE) && !invalid(STD_ERROR_HANDLE) {
        return;
    }
    // SAFETY: AttachConsole takes the constant parent process id and no pointer.
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_err() {
        return;
    }
    let handles = [
        (STD_OUTPUT_HANDLE, "CONOUT$", GENERIC_WRITE.0),
        (STD_ERROR_HANDLE, "CONOUT$", GENERIC_WRITE.0),
        (STD_INPUT_HANDLE, "CONIN$", (GENERIC_READ | GENERIC_WRITE).0),
    ];
    for (which, name, access) in handles {
        if !invalid(which) {
            continue;
        }
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: `wide` is a NUL-terminated UTF-16 console name that outlives this call;
        // CreateFileW opens the console device without dereferencing any other pointer.
        let opened: windows::core::Result<HANDLE> = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        };
        if let Ok(handle) = opened {
            // SAFETY: `handle` is a live handle returned by CreateFileW, and SetStdHandle only
            // records it as this process's standard handle for that kind.
            drop(unsafe { SetStdHandle(which, handle) });
        }
    }
}

/// The asking end of a pipe; a read or a write that takes longer than `wait` fails.
pub(crate) struct Asker {
    pipe: NamedPipeClient,
    runtime: Runtime,
    pub(crate) wait: Duration,
}

impl Read for Asker {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let (wait, heard) = (self.wait, hear(&mut self.pipe, buf));
        self.runtime.block_on(async { timeout(wait, heard).await? })
    }
}

impl Write for Asker {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let (wait, told) = (self.wait, tell(&mut self.pipe, buf));
        self.runtime.block_on(async { timeout(wait, told).await? })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

async fn hear(pipe: &mut (impl AsyncRead + Unpin), bytes: &mut [u8]) -> io::Result<usize> {
    let mut room = ReadBuf::new(bytes);
    poll_fn(|cx| Pin::new(&mut *pipe).poll_read(cx, &mut room)).await?;
    Ok(room.filled().len())
}

async fn tell(pipe: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> io::Result<usize> {
    poll_fn(|cx| Pin::new(&mut *pipe).poll_write(cx, bytes)).await
}

/// Reads the question of a connection and writes the answer behind it.
pub(crate) type Answer = dyn Fn(&mut Cursor<Vec<u8>>) -> Option<()> + Send + Sync;

/// A serving end. A program that keeps the other end open would keep the pipe's name taken, so it
/// is cut off when this one goes.
struct Served(NamedPipeServer);

impl Drop for Served {
    fn drop(&mut self) {
        drop(self.0.disconnect());
    }
}

/// The pipe a window answers on; its drop ends the answering and lets the pipe's name go.
#[derive(Debug)]
pub(crate) struct Answerer {
    stop: AbortHandle,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Answerer {
    fn drop(&mut self) {
        self.stop.abort();
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
        }
    }
}

/// Answers on the pipe `name`; `None` where somebody else holds that name. A connection has a
/// place only until it is answered, its `wait` is over, or sixteen newer ones came, so silent ones
/// never keep one out that asks.
pub(crate) fn serve_front(name: String, wait: Duration, answer: Arc<Answer>) -> Option<Answerer> {
    let runtime = new_runtime()?;
    let inside = runtime.enter();
    let mut next = new_instance(&name, true)?;
    drop(inside);
    let let_in = runtime.spawn(async move {
        let mut places = VecDeque::<JoinHandle<io::Result<usize>>>::new();
        while next.0.connect().await.is_ok() {
            // Made before the one that came can go: the name is never free in between.
            let came = mem::replace(&mut next, new_instance(&name, false)?);
            // Whoever has asked by now is answered first.
            yield_now().await;
            places.retain(|place| !place.is_finished());
            if places.len() >= 16 {
                places.pop_front()?.abort();
            }
            places.push_back(tokio::spawn(converse(came, wait, Arc::clone(&answer))));
        }
        None::<()>
    });
    let stop = let_in.abort_handle();
    let named = thread::Builder::new().name("front".into());
    let thread = Some(named.spawn(move || drop(runtime.block_on(let_in))).ok()?);
    Some(Answerer { stop, thread })
}

/// The window's thread answers one question at a time, so `answer` may hold up this one.
async fn converse(mut pipe: Served, wait: Duration, answer: Arc<Answer>) -> io::Result<usize> {
    let mut question = vec![0; 512];
    let length = timeout(wait, hear(&mut pipe.0, &mut question)).await??;
    question.truncate(length);
    let mut talk = Cursor::new(question);
    answer(&mut talk).ok_or(io::ErrorKind::InvalidData)?;
    tell(&mut pipe.0, &talk.get_ref()[length..]).await?;
    // Cut off at once, the other side could lose its answer: it goes first.
    timeout(wait, hear(&mut pipe.0, &mut [0])).await?
}

/// The connection to the window that answers on the pipe `name`, which may then come to the front;
/// `None` where nobody of this user lets it in within `wait`.
pub(crate) fn ask_front(name: &str, wait: Duration) -> Option<Asker> {
    let until = Instant::now() + wait;
    let busy = win32_error(ERROR_PIPE_BUSY).raw_os_error();
    let runtime = new_runtime()?;
    let pipe = loop {
        let _inside = runtime.enter();
        match ClientOptions::new().open(name) {
            Err(error) if error.raw_os_error() == busy && Instant::now() < until => {
                thread::sleep(Duration::from_millis(1));
            }
            opened => break opened.ok()?,
        }
    };
    let mut id = 0_u32;
    // SAFETY: the pipe is open for the call; `id` is a local.
    unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &raw mut id) }.ok()?;
    if !sid_matches(&token_sids(id)?.0, &token_sids(process::id())?.0) {
        return None;
    }
    // SAFETY: takes a process id and no pointer. Refused, the window only blinks in the taskbar.
    drop(unsafe { AllowSetForegroundWindow(id) });
    Some(Asker {
        pipe,
        runtime,
        wait: until.saturating_duration_since(Instant::now()),
    })
}

fn new_runtime() -> Option<Runtime> {
    let mut builder = runtime::Builder::new_current_thread();
    builder.enable_all().build().ok()
}

/// The pipe of the settings folder with this fingerprint, in this session.
pub(crate) fn pipe_name(fingerprint: u64) -> Option<String> {
    let mut session = 0_u32;
    // SAFETY: `session` is a local.
    unsafe { ProcessIdToSessionId(process::id(), &raw mut session) }.ok()?;
    Some(format!(r"\\.\pipe\sixstar-{session}-{fingerprint:016x}"))
}

/// A serving end of the pipe `name`, open to this user alone and to no other computer. The `first`
/// one is refused while anybody holds that name.
fn new_instance(name: &str, first: bool) -> Option<Served> {
    let (user, _) = token_sids(process::id())?;
    // The list's header and its one entry's take 16 bytes, and the SID follows.
    let mut room = vec![0_u64; user.len().saturating_add(2)];
    let size = u32::try_from(size_of_val(room.as_slice())).ok()?;
    let list = room.as_mut_ptr().cast::<ACL>();
    // SAFETY: `room` holds `size` bytes, aligned by `u64`.
    unsafe { InitializeAcl(list, size, ACL_REVISION) }.ok()?;
    let user = PSID(user.as_ptr().cast_mut().cast());
    // SAFETY: the list was just made with room for this valid SID, which lives for the call.
    unsafe { AddAccessAllowedAce(list, ACL_REVISION, FILE_ALL_ACCESS.0, user) }.ok()?;
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let descriptor = PSECURITY_DESCRIPTOR((&raw mut descriptor).cast());
    // SAFETY: room for one descriptor, of the only revision there is.
    unsafe { InitializeSecurityDescriptor(descriptor, 1) }.ok()?;
    // SAFETY: the descriptor was just made; it keeps the list's address, and both live to the end.
    unsafe { SetSecurityDescriptorDacl(descriptor, true, Some(list), false) }.ok()?;
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: size_u32::<SECURITY_ATTRIBUTES>(),
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: BOOL(0),
    };
    let attributes = (&raw mut attributes).cast();
    let mut options = ServerOptions::new();
    options
        .first_pipe_instance(first)
        .reject_remote_clients(true);
    // SAFETY: the attributes are valid, and they and what they point at live for the call.
    let made = unsafe { options.create_with_security_attributes_raw(name, attributes) };
    made.ok().map(Served)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs::OpenOptions;
    use std::os::windows::ffi::OsStringExt;
    use std::path::{Path, PathBuf};
    use std::process::{self, Command};
    use std::sync::Arc;
    use std::time::Duration;
    use std::{env, fs};

    use windows::Win32::UI::Shell::COPYENGINE_E_RECYCLE_SIZE_TOO_BIG;

    use super::{
        ask_front, bin_key, move_new, new_instance, new_runtime, pipe_name, recycle, recycle_room,
        serve_front, sparse_file, wide_path,
    };

    #[test]
    fn the_bin_takes_a_folder_whole_and_leaves_what_is_too_large_for_it() {
        let home = tempfile::tempdir().expect("a folder");
        let folder = home.path().join("saves");
        let file = folder.join("slot");
        fs::create_dir_all(&folder).expect("make the folder");
        fs::write(&file, b"a save").expect("write the save");
        let place = recycle(&folder).expect("the bin takes it");
        fs::symlink_metadata(&folder).expect_err("it went");
        assert_eq!(fs::read(place.join("slot")).expect("in the bin"), b"a save");
        move_new(&place, &folder).expect("it comes back");
        assert_eq!(fs::read(&file).expect("back in place"), b"a save");

        let large = home.path().join("large");
        sparse_file(&large, 1 << 40);
        assert!(recycle_room(&large) < 1 << 40);
        let refused = recycle(&large).expect_err("too large for the bin");
        let too_large = COPYENGINE_E_RECYCLE_SIZE_TOO_BIG.0;
        assert_eq!(refused.raw_os_error(), Some(too_large));
        assert_eq!(fs::metadata(&large).expect("it stays").len(), 1 << 40);
    }

    /// Runs `lines` in diskpart.
    fn diskpart(home: &Path, lines: &str) {
        let script = home.join("diskpart.txt");
        fs::write(&script, lines).expect("write the script");
        let status = Command::new("diskpart").arg("/s").arg(&script).status();
        assert!(status.expect("run diskpart").success(), "{lines}");
    }

    /// A drive in a file, attached for as long as this lives.
    struct Drive {
        home: tempfile::TempDir,
        file: PathBuf,
    }

    impl Drop for Drive {
        fn drop(&mut self) {
            let select = format!("select vdisk file=\"{}\"", self.file.display());
            diskpart(self.home.path(), &format!("{select}\ndetach vdisk\n"));
        }
    }

    /// The bin is switched off on a drive of the test's own, as the setting is the drive's. To
    /// attach one takes an administrator: GitHub's machines run the test, others pass it by.
    #[test]
    fn a_bin_that_is_off_deletes_nothing() {
        if env::var_os("GITHUB_ACTIONS").is_none() {
            return;
        }
        let home = tempfile::tempdir().expect("a folder");
        let file = home.path().join("drive.vhdx");
        let drive = Drive { home, file };
        diskpart(
            drive.home.path(),
            &format!(
                "create vdisk file=\"{}\" maximum=256 type=expandable\nattach vdisk\n\
                 create partition primary\nformat fs=ntfs quick\nassign letter=R\n",
                drive.file.display()
            ),
        );
        let save = Path::new(r"R:\save");
        fs::write(save, b"a save").expect("write the save");
        assert!(recycle_room(save) > 0, "the bin is on at first");
        let key = format!(r"HKCU\{}", bin_key(save).expect("the drive's key"));
        for (name, number) in [("MaxCapacity", "100"), ("NukeOnDelete", "1")] {
            let mut set = Command::new("reg");
            set.args(["add", &key, "/v", name, "/t", "REG_DWORD", "/d", number]);
            assert!(set.arg("/f").status().expect("run reg").success());
        }

        assert_eq!(recycle_room(save), 0);
        let place = recycle(save).unwrap_or_else(|_refused| save.to_owned());
        let kept = fs::read(&place).expect("the save is there or in the bin");

        let removed = Command::new("reg").args(["delete", &key, "/f"]).status();
        assert!(removed.expect("run reg").success());
        assert_eq!(kept, b"a save");
    }

    /// The pipe of the system's own logon service, which lets everybody in and runs as another
    /// user: its answer could end every second start without a window.
    #[test]
    fn a_pipe_of_another_users_program_is_asked_nothing() {
        let pipe = r"\\.\pipe\lsass";
        let opened = OpenOptions::new().read(true).write(true).open(pipe);
        drop(opened.expect("the system's pipe lets this user in"));
        assert!(ask_front(pipe, Duration::from_secs(1)).is_none());
    }

    /// Whoever made the pipe first would hear the questions meant for the window.
    #[test]
    fn a_window_answers_nobody_while_somebody_else_holds_its_pipes_name() {
        let name = pipe_name(u64::from(process::id())).expect("a name");
        let serve = || serve_front(name.clone(), Duration::from_secs(1), Arc::new(|_| None));
        let runtime = new_runtime().expect("a runtime");
        let inside = runtime.enter();
        let theirs = new_instance(&name, true).expect("make the pipe first");
        assert!(serve().is_none());
        drop(theirs);
        drop(inside);
        drop(runtime);
        assert!(serve().is_some());
    }

    /// The path `wide_path` returns, without its NUL.
    fn text(path: &str) -> String {
        let units = wide_path(Path::new(path)).expect("a path without a NUL");
        assert_eq!(units.last(), Some(&0), "{path}");
        OsString::from_wide(&units[..units.len() - 1])
            .into_string()
            .expect("a path of text")
    }

    #[test]
    fn a_long_path_takes_the_verbatim_prefix_std_gives_its_own() {
        // 246 characters, 247 units with its NUL: below the length at which std prefixes.
        let below = format!(r"C:\{}", "d".repeat(243));
        assert_eq!(below.len(), 246);
        assert_eq!(text(&below), below);

        // 247 characters, 248 units with its NUL: the first length std prefixes, because a new
        // folder's path is refused from 248 already.
        let edge = format!(r"C:\{}", "d".repeat(244));
        assert_eq!(edge.len(), 247);
        assert_eq!(text(&edge), format!(r"\\?\{edge}"));

        let d = "d".repeat(80);
        let long_drive = format!(r"C:\{d}\{d}\{d}\{d}");
        let drive = format!(r"\\?\C:\{d}\{d}\{d}\{d}");
        let long_unc = format!(r"\\server\share\{d}\{d}\{d}\{d}");
        let unc = format!(r"\\?\UNC\server\share\{d}\{d}\{d}\{d}");
        let slashes = format!(r"C:/one/two/{d}/{d}/{d}/{d}");
        let long_slashes = format!(r"\\?\C:\one\two\{d}\{d}\{d}\{d}");
        let dots = format!(r"C:\{d}\{d}\..\{d}\{d}\{d}");
        let verbatim = format!(r"\\?\C:\{d}\{d}\{d}\{d}");
        let verbatim_unc = format!(r"\\?\UNC\server\share\{d}\{d}\{d}\{d}");
        for (path, want) in [
            (long_drive.as_str(), drive.as_str()),
            (long_unc.as_str(), unc.as_str()),
            (slashes.as_str(), long_slashes.as_str()),
            (dots.as_str(), drive.as_str()),
            (verbatim.as_str(), verbatim.as_str()),
            (verbatim_unc.as_str(), verbatim_unc.as_str()),
            (r"\\server\share\one", r"\\server\share\one"),
            (r"C:/one/two", r"C:\one\two"),
            (r"C:\one\..\two", r"C:\two"),
        ] {
            assert_eq!(text(path), want, "{path}");
        }
    }
}
