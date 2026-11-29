//! The host's network, as the broker reaches another of the person's own
//! devices through it.

/// How an invocation on another of the person's devices ended there.
pub type OwnDeviceOutcome = Result<tilo_actions::ActionOutput, Box<tilo_actions::ActionFailure>>;

/// Carrying an application's action to another of the person's own
/// devices and bringing its outcome back, run by the host's network. The
/// broker answers it under [`tilo_action_services::own_device::PROVIDER`]
/// only to the person at this device, for an application's own actions;
/// the host decides whether the device is one of theirs.
pub trait OwnDeviceActions: Send + Sync {
    /// Send `request` to the device `checked` names, for the person
    /// `caller` is, addressed by [`Checked::forwarded`] to the workspace the
    /// host picks. The other device's outcome arrives on the returned
    /// answer; nothing waits for it here.
    ///
    /// [`Checked::forwarded`]: tilo_action_services::own_device::Checked::forwarded
    fn invoke(
        &self,
        caller: &tilo_actions::remote::Caller,
        checked: &tilo_action_services::own_device::Checked,
        request: &tilo_actions::remote::InvokeRequest,
    ) -> Result<
        tilo_actions::remote::Pending<OwnDeviceOutcome>,
        tilo_actions::remote::ActionCallError,
    >;

    /// Ask the device `checked` names to stop the invocation `invocation` this device sent it
    /// for `caller`: what its caller cancelling it here means where it runs. The other device
    /// answers it as cancelled, and that outcome arrives on [`Self::invoke`]'s answer.
    fn cancel(
        &self,
        caller: &tilo_actions::remote::Caller,
        checked: &tilo_action_services::own_device::Checked,
        invocation: tilo_actions::InvocationId,
    ) -> tilo_actions::remote::Pending<Result<(), tilo_actions::remote::ActionCallError>>;
}
