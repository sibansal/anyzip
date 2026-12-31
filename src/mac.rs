//! macOS integration: opening files from Finder, file icons, default-app
//! associations and Finder Quick Actions.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Context;
use core_foundation::base::TCFType;
use core_foundation::string::{CFString, CFStringRef};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationWillFinishLaunchingNotification, NSBitmapImageFileType,
    NSBitmapImageRep, NSImage, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSNotification, NSNotificationCenter, NSObject, NSString, NSURL,
};

pub const BUNDLE_ID: &str = "io.github.anyzip";

static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static WAKE: Mutex<Option<egui::Context>> = Mutex::new(None);

pub fn set_wake(ctx: egui::Context) {
    *WAKE.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx);
}

/// Files Finder has asked the app to open since the last call.
pub fn take_opened() -> Vec<PathBuf> {
    std::mem::take(&mut *OPENED.lock().unwrap_or_else(|e| e.into_inner()))
}

extern "C-unwind" fn open_urls(
    _this: &AnyObject,
    _cmd: Sel,
    _app: &AnyObject,
    urls: &NSArray<NSURL>,
) {
    let paths = urls
        .iter()
        .filter_map(|u| u.path())
        .map(|p| PathBuf::from(p.to_string()));
    OPENED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .extend(paths);
    if let Some(ctx) = WAKE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        ctx.request_repaint();
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AnyZipLaunchObserver"]
    struct LaunchObserver;

    impl LaunchObserver {
        #[unsafe(method(willLaunch:))]
        fn will_launch(&self, _n: &NSNotification) {
            add_open_handler(MainThreadMarker::from(self));
        }
    }
);

/// The window toolkit owns the application delegate, so the handler is added to
/// its class rather than replacing it.
fn add_open_handler(mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    let Some(delegate) = app.delegate() else {
        return;
    };
    let object: &AnyObject = delegate.as_ref();
    let class: *const AnyClass = object.class();
    type Handler = extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>);
    // SAFETY: the function signature matches the `v@:@@` type encoding, and
    // class_addMethod leaves an existing implementation untouched.
    unsafe {
        let imp: Imp = std::mem::transmute::<Handler, Imp>(open_urls);
        objc2::ffi::class_addMethod(
            class.cast_mut(),
            sel!(application:openURLs:),
            imp,
            c"v@:@@".as_ptr(),
        );
    }
}

/// Call before the event loop is created.
pub fn watch_for_opened_files() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let observer: Retained<LaunchObserver> = unsafe { msg_send![LaunchObserver::alloc(mtm), init] };
    // SAFETY: the selector takes one notification argument; the observer is
    // leaked so it outlives the registration.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &observer,
            sel!(willLaunch:),
            Some(NSApplicationWillFinishLaunchingNotification),
            None,
        );
    }
    std::mem::forget(observer);
}

fn png_of(image: &NSImage) -> Option<egui::ColorImage> {
    // SAFETY: null arguments request the image's default representation.
    let cg =
        unsafe { image.CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None) }?;
    let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &cg);
    // SAFETY: an empty property dictionary is valid for PNG output.
    let data = unsafe {
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }?;
    decode_png(&data.to_vec())
}

pub fn decode_png(bytes: &[u8]) -> Option<egui::ColorImage> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let size = [info.width as usize, info.height as usize];
    let data = &buf[..info.buffer_size()];
    match info.color_type {
        png::ColorType::Rgba => Some(egui::ColorImage::from_rgba_unmultiplied(size, data)),
        png::ColorType::Rgb => Some(egui::ColorImage::from_rgb(size, data)),
        _ => None,
    }
}

/// Caches the system's icon per file type.
#[derive(Default)]
pub struct Icons {
    cache: HashMap<String, Option<egui::TextureHandle>>,
}

impl Icons {
    /// `real` is the file on disk, when there is one.
    pub fn get(
        &mut self,
        ctx: &egui::Context,
        name: &str,
        is_dir: bool,
        real: Option<&Path>,
    ) -> Option<egui::TextureHandle> {
        let ext = name
            .rsplit_once('.')
            .map(|x| x.1.to_ascii_lowercase())
            .unwrap_or_default();
        // Bundles and volumes carry their own icons.
        let own = real.filter(|p| {
            (is_dir && (ext == "app" || p.parent() == Some(Path::new("/Volumes")))) || ext == "icns"
        });
        let key = match own {
            Some(p) => p.display().to_string(),
            None if is_dir => "/folder".into(),
            None => ext.clone(),
        };
        self.cache
            .entry(key.clone())
            .or_insert_with(|| {
                let ws = NSWorkspace::sharedWorkspace();
                let image = match own {
                    Some(p) => ws.iconForFile(&NSString::from_str(&p.to_string_lossy())),
                    None => {
                        let kind = if is_dir {
                            "public.folder"
                        } else {
                            ext.as_str()
                        };
                        #[allow(deprecated)]
                        ws.iconForFileType(&NSString::from_str(kind))
                    }
                };
                image.setSize(objc2_foundation::NSSize::new(64.0, 64.0));
                png_of(&image).map(|img| ctx.load_texture(key, img, egui::TextureOptions::LINEAR))
            })
            .clone()
    }
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn UTTypeCreatePreferredIdentifierForTag(
        tag_class: CFStringRef,
        tag: CFStringRef,
        conforming: CFStringRef,
    ) -> CFStringRef;
    fn LSSetDefaultRoleHandlerForContentType(
        content_type: CFStringRef,
        role: u32,
        bundle_id: CFStringRef,
    ) -> i32;
    fn LSCopyDefaultRoleHandlerForContentType(content_type: CFStringRef, role: u32) -> CFStringRef;
}

const ROLE_ALL: u32 = 0xFFFF_FFFF;

fn content_type(ext: &str) -> Option<CFString> {
    let class = CFString::from_static_string("public.filename-extension");
    let tag = CFString::new(ext);
    // SAFETY: both strings are valid for the call; the result follows the
    // create rule.
    unsafe {
        let id = UTTypeCreatePreferredIdentifierForTag(
            class.as_concrete_TypeRef(),
            tag.as_concrete_TypeRef(),
            std::ptr::null(),
        );
        (!id.is_null()).then(|| CFString::wrap_under_create_rule(id))
    }
}

/// Bundle identifier of the app that opens files with this extension.
pub fn default_handler(ext: &str) -> Option<String> {
    let kind = content_type(ext)?;
    // SAFETY: the result, if not null, follows the copy rule.
    unsafe {
        let id = LSCopyDefaultRoleHandlerForContentType(kind.as_concrete_TypeRef(), ROLE_ALL);
        (!id.is_null()).then(|| CFString::wrap_under_create_rule(id).to_string())
    }
}

pub fn set_default_handler(ext: &str, bundle_id: &str) -> anyhow::Result<()> {
    let kind = content_type(ext).context("unknown file type")?;
    let id = CFString::new(bundle_id);
    // SAFETY: both strings are valid for the duration of the call.
    let status = unsafe {
        LSSetDefaultRoleHandlerForContentType(
            kind.as_concrete_TypeRef(),
            ROLE_ALL,
            id.as_concrete_TypeRef(),
        )
    };
    anyhow::ensure!(
        status == 0,
        "macOS did not accept the association for .{ext} (error {status}). \
         Install AnyZip.app in Applications and try again."
    );
    Ok(())
}

/// The enclosing `.app`, when running from a bundle.
pub fn bundle_path() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(Path::to_path_buf)
}

fn services_dir() -> anyhow::Result<PathBuf> {
    Ok(dirs::home_dir()
        .context("no home folder")?
        .join("Library/Services"))
}

const SERVICE_PREFIX: &str = "AnyZip - ";

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Replaces the installed Quick Actions with one per (title, action).
pub fn install_services(items: &[(&str, &str)]) -> anyhow::Result<()> {
    let dir = services_dir()?;
    std::fs::create_dir_all(&dir)?;
    for entry in std::fs::read_dir(&dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(SERVICE_PREFIX) && name.ends_with(".workflow") {
            std::fs::remove_dir_all(entry.path())?;
        }
    }
    let launch = match bundle_path() {
        Some(app) => format!(
            "/usr/bin/open -n -a {} --args",
            shell_quote(&app.to_string_lossy())
        ),
        None => format!(
            "{} ",
            shell_quote(&std::env::current_exe()?.to_string_lossy())
        ),
    };
    for (title, action) in items {
        let name = format!("{SERVICE_PREFIX}{}", title.replace(['/', ':'], "-"));
        let contents = dir.join(format!("{name}.workflow")).join("Contents");
        std::fs::create_dir_all(&contents)?;
        let script = format!("{launch} --action {} \"$@\"", shell_quote(action));
        std::fs::write(
            contents.join("Info.plist"),
            include_str!("../packaging/service-Info.plist").replace("@TITLE@", &xml(&name)),
        )?;
        std::fs::write(
            contents.join("document.wflow"),
            include_str!("../packaging/service.wflow").replace("@SCRIPT@", &xml(&script)),
        )?;
    }
    // Ask the pasteboard server to rescan the Services folder.
    let _ = std::process::Command::new("/System/Library/CoreServices/pbs")
        .arg("-update")
        .status();
    Ok(())
}

pub fn installed_services() -> Vec<String> {
    let Ok(dir) = services_dir() else {
        return Vec::new();
    };
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            Some(
                n.strip_prefix(SERVICE_PREFIX)?
                    .strip_suffix(".workflow")?
                    .to_string(),
            )
        })
        .collect()
}
