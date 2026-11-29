//! The disks a workspace's backups are kept on, worked on for the device
//! ([`tilo_workspace_backup::disk::remote`]): a drive plugged into this computer, or a folder of
//! it. The device's daemon may run as an account that never reads a person's files or drives, so
//! it asks the person's session each step of a backup kept there, and the session carries it out
//! as the person.

use std::sync::Arc;

use serde::Deserialize;
use tilo_actions::remote::Pending;
use tilo_actions::remote::admitted::top_level;
use tilo_actions::remote::{Admitted, Caller, InvokeArgument, InvokeRequest, Outcome};
use tilo_actions::{
    ActionAddress, ActionContract, ActionDescriptor, ActionOutput, ExecutionLocus, InputSpec,
    OperationKind,
};
use tilo_broker_core::BrokerActor;
use tilo_workspace_backup::StoreError;
use tilo_workspace_backup::disk::Disk;
use tilo_workspace_backup::disk::remote::{self, Ask, Steps, Which};

/// The steps on the person's disks, between the pieces of the objects on their way.
#[derive(Default)]
pub(crate) struct BackupDisks {
    steps: Arc<Steps>,
}

impl BackupDisks {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
}

/// One step, on one disk.
#[derive(Deserialize)]
struct Asked {
    disk: Which,
    ask: Ask,
}

/// The folder a drive with the file system `uuid` is mounted at now.
fn mounted(uuid: &str) -> Result<String, StoreError> {
    let devices = block_devices::lsblk::Lsblk::new("NAME,UUID,MOUNTPOINT,MOUNTPOINTS")
        .list()
        .ok_or_else(|| {
            StoreError::Refused("the drives of this computer could not be read".to_owned())
        })?;
    devices
        .iter()
        .flat_map(block_devices::lsblk::BlockDevice::descendants)
        .filter(|device| device.uuid.as_deref() == Some(uuid))
        .find_map(|device| device.all_mountpoints().first().map(|at| (*at).to_owned()))
        .ok_or(StoreError::Unplugged)
}

fn disk(which: &Which) -> Result<Disk, StoreError> {
    let root = match which {
        Which::Drive { uuid } => mounted(uuid)?,
        Which::Folder { path } => path.clone(),
    };
    Disk::new(root).map_err(|error| StoreError::Refused(error.to_string()))
}

fn descriptor() -> ActionDescriptor {
    ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: ActionAddress::new(remote::RESOURCE, remote::ACTION),
        resource_kind: remote::RESOURCE.into(),
        resource_label: "Backup disks".into(),
        action_label: "Step".into(),
        keywords: Vec::new(),
        icon: None,
        description: None,
        locus: ExecutionLocus::default(),
        kind: OperationKind::Effect,
        contract: ActionContract::default(),
        input: InputSpec::None,
        params: Vec::new(),
        view: None,
    }
}

impl tilo_actions::remote::Admits for BackupDisks {
    const PROVIDER: &'static str = remote::PROVIDER;
    // A provider named `session.` is the shell's, admitted under its app.
    const APP: &'static str = "so.tilo.shell";

    fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
        top_level(vec![descriptor()])
    }

    /// Carry out a step the device's dispatch admitted for `caller`: only the person's own code
    /// works on their disks.
    fn start(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        _admitted: &Admitted,
    ) -> Result<Pending<Outcome>, String> {
        BrokerActor::for_caller(caller)
            .direct_person()
            .ok_or("only you keep backups on your disks")?;
        if request.target.address.resource != remote::RESOURCE
            || request.target.address.action != remote::ACTION
        {
            return Err("unknown backup disk step".into());
        }
        let InvokeArgument::Json(arguments) = &request.argument else {
            return Err("a backup disk step takes typed arguments".into());
        };
        let asked: Asked = serde_json::from_value(serde_json::Value::Object(arguments.clone()))
            .map_err(|error| format!("not a backup disk step: {error}"))?;
        let steps = Arc::clone(&self.steps);
        let (answer_with, answered) = tilo_actions::remote::pending();
        // The disk is read and written off the calling thread.
        std::thread::spawn(move || {
            let answer = match disk(&asked.disk) {
                Ok(disk) => steps.answer(&disk, asked.ask),
                Err(error) => remote::failed(&error),
            };
            answer_with.complete(Ok(ActionOutput {
                value: Some(serde_json::to_value(answer).unwrap_or_default()),
                resources: Vec::new(),
            }));
        });
        Ok(answered)
    }
}
