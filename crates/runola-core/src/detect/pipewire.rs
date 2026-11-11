//! Watches the PipeWire registry for audio input streams other apps open.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

use anyhow::{Context, Result, anyhow};
use pipewire as pw;
use pw::types::ObjectType;

use super::{MicEvent, MicUser, OWN_APP_NAME};

pub(super) struct Handle {
    quit: pw::channel::Sender<()>,
    thread: JoinHandle<()>,
}

impl Handle {
    pub(super) fn stop(self) {
        let _ = self.quit.send(());
        let _ = self.thread.join();
    }
}

pub(super) fn watch(on_event: Box<dyn FnMut(MicEvent) + Send>) -> Result<Handle> {
    let (quit, quit_rx) = pw::channel::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
    let thread = std::thread::Builder::new()
        .name("runola-detect".into())
        .spawn(move || {
            if let Err(e) = run(on_event, quit_rx, &ready_tx) {
                let _ = ready_tx.send(Err(e));
            }
        })
        .context("starting the detection thread")?;
    ready_rx.recv().map_err(|_| anyhow!("the detection thread ended before it was ready"))??;
    Ok(Handle { quit, thread })
}

fn run(
    on_event: Box<dyn FnMut(MicEvent) + Send>,
    quit: pw::channel::Receiver<()>,
    ready: &Sender<Result<()>>,
) -> Result<()> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None).context("creating a PipeWire loop")?;
    let context = pw::context::ContextRc::new(&mainloop, None).context("creating a PipeWire context")?;
    let core = context.connect_rc(None).context("connecting to PipeWire (is it running?)")?;
    let registry = core.get_registry_rc().context("reading the PipeWire registry")?;

    let on_event = Rc::new(RefCell::new(on_event));
    let open: Rc<RefCell<HashMap<u32, MicUser>>> = Rc::default();
    let _listener = registry
        .add_listener_local()
        .global({
            let (on_event, open) = (on_event.clone(), open.clone());
            move |object| {
                let Some(props) = object.props else { return };
                // An app recording from an input shows up as this class of node.
                if object.type_ != ObjectType::Node || props.get(*pw::keys::MEDIA_CLASS) != Some("Stream/Input/Audio") {
                    return;
                }
                let app = props.get(*pw::keys::APP_NAME).or_else(|| props.get(*pw::keys::NODE_NAME)).unwrap_or("");
                if app.is_empty() || app == OWN_APP_NAME {
                    return;
                }
                let user = MicUser { id: object.id, app: app.to_owned() };
                open.borrow_mut().insert(object.id, user.clone());
                (on_event.borrow_mut())(MicEvent::Opened(user));
            }
        })
        .global_remove(move |id| {
            if let Some(user) = open.borrow_mut().remove(&id) {
                (on_event.borrow_mut())(MicEvent::Closed(user));
            }
        })
        .register();

    let _quit = quit.attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        move |()| mainloop.quit()
    });
    let _ = ready.send(Ok(()));
    mainloop.run();
    Ok(())
}
