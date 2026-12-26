//! What Entra PIM says it did with a role request. PIM answers 201 to a
//! request it only wrote down: its `status` says whether the role was given or
//! taken, waits for someone's approval, or was refused.

use super::NEEDS_PORTAL;
use crate::api::ApiError;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    Assign,
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// PIM says it is done.
    Finished,
    /// Someone has to approve it first.
    Waiting,
    /// Under way, or a status this version does not know: only reading the
    /// role itself tells.
    Unsure,
}

/// Reads the answer to a request: an error when PIM did not do what was
/// asked, and, for a removal, also while someone has to approve it.
pub(crate) fn check(answer: &Value, asked: Asked) -> Result<State, String> {
    let status = answer.get("status").and_then(Value::as_str).unwrap_or_default();
    match (status, asked) {
        ("Provisioned" | "Granted", Asked::Assign) | ("Revoked", Asked::Remove) => Ok(State::Finished),
        ("PendingApproval" | "PendingAdminDecision", Asked::Assign) => Ok(State::Waiting),
        ("PendingApproval" | "PendingAdminDecision", Asked::Remove) => {
            Err("The request to remove this role waits for an approval in Entra PIM, so the role is still active. Approve it in the Entra admin center (Privileged Identity Management > Approve requests), then choose Dehydrate lab again.".into())
        }
        ("Denied" | "Failed" | "Canceled" | "Revoked", Asked::Assign) => Err(format!("Entra PIM did not give this role (request status: {status}). See the request in the Entra admin center (Privileged Identity Management > Microsoft Entra roles > Pending requests), then choose Continue hydrating.")),
        ("Denied" | "Failed" | "Canceled", Asked::Remove) => Err(format!("Entra PIM did not remove this role (request status: {status}). Choose Dehydrate lab again, or remove the role in the Entra admin center (Privileged Identity Management > Microsoft Entra roles > Assignments).")),
        _ => Ok(State::Unsure),
    }
}

/// An earlier request for the same role still waits: asking again is refused.
pub(crate) fn already_asked(error: &ApiError) -> bool {
    error.to_string().contains("PendingRoleAssignmentRequest")
}

/// What the person does while requests wait for an approval.
pub(crate) fn approve(roles: &[String]) -> String {
    format!(
        "{NEEDS_PORTAL} This tenant's Entra PIM asks for an approval before these roles are active: {}. In the Entra admin center, open Privileged Identity Management > Approve requests, approve them there (someone else may have to), then choose Check now.",
        roles.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_request_is_only_done_when_pim_says_so() {
        let of = |status: &str, asked| check(&json!({ "status": status }), asked);
        assert_eq!(of("Provisioned", Asked::Assign), Ok(State::Finished));
        assert_eq!(of("PendingApproval", Asked::Assign), Ok(State::Waiting));
        assert_eq!(of("PendingProvisioning", Asked::Assign), Ok(State::Unsure));
        assert_eq!(of("SomethingNew", Asked::Remove), Ok(State::Unsure));
        assert_eq!(check(&json!({}), Asked::Remove), Ok(State::Unsure));
        assert_eq!(of("Revoked", Asked::Remove), Ok(State::Finished));
        assert!(of("Denied", Asked::Assign).unwrap_err().contains("Denied") && of("Failed", Asked::Remove).is_err());
        assert!(of("PendingApproval", Asked::Remove).unwrap_err().contains("still active"));
    }
}
