//! The Builds page's "Request a build" row: asks GitHub whether it still has SixStar's
//! repository, then opens the browser on the filled-in request.

use std::sync::Arc;
use std::thread;

use super::{Message, Worker, deliver};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::preset::model_name;
use crate::engine::request::Site;
use crate::ui::screen::Platform;

impl Worker {
    /// The card's model name a request names: the card the last system check named, without its
    /// driver's tag; `None` where that check named none, or none has answered yet, as on macOS.
    fn request_card(&self) -> Option<String> {
        #[cfg(any(target_os = "linux", windows))]
        {
            self.current_build_card()
                .map(|card| model_name(&card.name).to_owned())
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            None
        }
    }

    /// A press on "Request a build": asks GitHub which site to open and then opens the browser,
    /// on a thread of its own so that nothing else waits; a press while one is asking does
    /// nothing.
    pub(super) fn request_build(&mut self) {
        if self.request.asking {
            return;
        }
        self.request.asking = true;
        self.request.failed = None;
        let system = system_name(self.screen.platform);
        let card = self.request_card();
        let ask_site = Arc::clone(&self.parts.ask_site);
        let open_browser = Arc::clone(&self.parts.open_browser);
        let log = Arc::clone(&self.parts.log);
        let sender = self.sender.clone();
        let started = thread::Builder::new()
            .name("build request".into())
            .spawn(move || {
                let site = Site::for_answer(ask_site());
                let address = site.address(system, card.as_deref());
                let opened = open_browser(address.as_str());
                if let Err(error) = &opened {
                    log(&format!("opening {address}: {error}"));
                }
                deliver(&sender, Message::RequestOpened(site, opened.is_ok()));
            });
        if let Err(error) = started {
            self.log("the build request thread", &error);
            self.request.asking = false;
        }
    }

    /// The browser's answer to a request: the row stops asking, and says where to go by hand when
    /// no browser opened.
    pub(super) fn request_opened(&mut self, site: Site, opened: bool) {
        self.request.asking = false;
        self.request.failed = (!opened).then_some(site);
    }
}

/// The system as a build request names it.
fn system_name(platform: Platform) -> &'static str {
    match platform {
        Platform::Linux => "Linux",
        Platform::Windows => "Windows",
        Platform::MacOs => "macOS",
    }
}
