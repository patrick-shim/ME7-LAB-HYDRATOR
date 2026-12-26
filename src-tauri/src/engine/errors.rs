//! Microsoft's errors as one readable sentence with the next action, and the
//! failures (network or sign-in lost) that end a whole run.

/// A cleanup failure as the user should read it: Microsoft's answer in one
/// sentence, naming the button that runs the cleanup again. `again` is that
/// button with "again" ("Save cost again"), as it reads after "choose".
pub fn cleanup_reason(error: &str, again: &str) -> String {
    // The advice after Microsoft's answer names Continue hydrating, and an
    // undo's own sentences name Dehydrate lab again. The window knows these
    // two spellings and no other: it puts them back to find the sentence's
    // translation, then names the cleanup's own button in it.
    readable_message(error).replace("Continue hydrating", again).replace("Dehydrate lab again", again)
}

/// What Microsoft said, closed as a sentence. Its messages often end in a
/// link, or are cut, with no full stop: the app's next sentence would run on
/// from it, and the window could not tell the two apart to translate them.
pub fn closed(message: &str) -> String {
    let message = message.trim();
    if message.is_empty() || message.ends_with(['.', '!', '?', '…']) {
        message.to_owned()
    } else {
        format!("{message}.")
    }
}

/// A stored step message as the user should read it.
pub fn readable_message(message: &str) -> String {
    if message.contains("hostname is already used") {
        return "The VM could not join Entra: Entra still holds a device with its name from an earlier build. Choose Continue hydrating: the app replaces the VM under a new name.".into();
    }
    if api_failure(message).is_some() || (message.contains(" returned ") && message.contains('{')) {
        return summarize_error(message);
    }
    message.to_owned()
}

/// A Microsoft API failure as the API client words it:
/// "<METHOD> <path> returned <status> (<code>): <message>", maybe after the
/// caller's own words and "Permission required: " or "Not found: ".
/// Gives (the caller's words, status, code, message).
fn api_failure(error: &str) -> Option<(&str, u16, &str, &str)> {
    let at = ["GET /", "POST /", "PUT /", "PATCH /", "DELETE /"].iter().filter_map(|m| error.find(m)).min()?;
    let rest = &error[at..];
    let returned = rest.find(" returned ")?;
    let after = &rest[returned + " returned ".len()..];
    let status: u16 = after.get(..3)?.parse().ok().filter(|code| (100..600).contains(code))?;
    let mut tail = &after[3..];
    let mut code = "";
    if let Some(inner) = tail.strip_prefix(" (") {
        let close = inner.find(')')?;
        code = &inner[..close];
        tail = &inner[close + 1..];
    }
    let message = tail.strip_prefix(':').unwrap_or(tail).trim();
    let before = error[..at].trim_end();
    let before = before.strip_suffix("Permission required:").or_else(|| before.strip_suffix("Not found:")).unwrap_or(before).trim_end();
    Some((before, status, code, message))
}

/// 403 codes that mean the account or the lab app lacks a permission.
const PERMISSION_CODES: [&str; 6] = ["Authorization_RequestDenied", "AuthorizationFailed", "Forbidden", "accessDenied", "InsufficientPermissions", "LinkedAuthorizationFailed"];

/// The first sentence of a Microsoft message, at most 220 characters.
fn first_sentence(message: &str) -> String {
    let first: String = message.split(". ").next().unwrap_or(message).chars().take(220).collect();
    first.trim_end_matches('.').trim().to_owned()
}

/// The reason behind Azure and Microsoft Graph codes the lab meets often,
/// in the app's own words so the window can translate it. Microsoft's own
/// sentence follows it, untranslated, as evidence.
pub(crate) fn known_reason(code: &str) -> Option<&'static str> {
    Some(match code {
        "RequestDisallowedByPolicy" | "RequestDisallowedByAzure" => "An Azure Policy of this subscription does not allow it.",
        "SkuNotAvailable" | "AllocationFailed" | "ZonalAllocationFailed" | "OverconstrainedAllocationRequest" | "OverconstrainedZonalAllocationRequest" => {
            "Azure has no room for this VM size in this region right now."
        }
        "QuotaExceeded" => "The subscription's quota for this is used up in this region.",
        // Foundry (Cognitive Services) model deployments.
        "InsufficientQuota" => "The subscription has no quota left for this model in this region.",
        "DeploymentModelNotSupported" | "ModelNotSupported" => "This region does not offer the model, or not as this kind of deployment.",
        "ServiceModelDeprecated" | "ModelDeprecated" => "Microsoft has retired this model version.",
        "NoRegisteredProviderFound" | "LocationNotAvailableForResourceType" => "Azure does not offer this in the location the app asked for.",
        "MissingSubscriptionRegistration" => "The subscription has not registered the Azure service this needs yet.",
        "PublicAccessNotPermitted" => "The storage account does not allow public access.",
        "ReadOnlyDisabledSubscription" | "SubscriptionNotFound" => "The Azure subscription is disabled or no longer exists.",
        "ScopeLocked" => "A lock on the resource or its resource group stops the change.",
        "ResourceGroupBeingDeleted" => "Azure is still deleting the resource group.",
        "PendingRoleAssignmentRequest" => "An earlier request for this role still waits for a decision in Entra PIM.",
        "MailboxNotEnabledForRESTAPI" | "MailboxNotFound" => "The account has no Exchange Online mailbox.",
        _ => return None,
    })
}

/// Azure answers NoRegisteredProviderFound both for a location it does not
/// offer and for an API version it no longer takes; its message always names
/// the version and the versions it takes. Only a version missing from that
/// list is the app's to fix.
fn api_version_retired(code: &str, message: &str) -> bool {
    let quoted = |after: &str| message.split_once(after).and_then(|(_, rest)| rest.split('\'').next()).map(str::trim);
    ["UnsupportedApiVersionValue", "InvalidApiVersionParameter", "InvalidResourceType"].iter().any(|c| c.eq_ignore_ascii_case(code)) || code == "NoRegisteredProviderFound"
        && match (quoted("API version '"), quoted("supported api-versions are '")) {
            (Some(asked), Some(taken)) if !asked.is_empty() => !taken.split(',').any(|v| v.trim().eq_ignore_ascii_case(asked)),
            _ => false,
        }
}

/// Microsoft no longer knows the address the app asked: a feature that moved
/// or was withdrawn, which says nothing about whether it is on.
pub(crate) const MOVED: &str = "Microsoft no longer answers at the address this version of the app uses for this, so the app could not check it and changed nothing here. On App settings, choose Check for updates, then try again.";

/// Azure refuses changes from a sign-in without multifactor authentication
/// with the codes it also uses for an Azure Policy: its message tells them apart.
const MFA_NEEDED: &str = "Azure asks for multifactor authentication (MFA) for this change, and this sign-in did not use it. On Connect, choose Sign in again and finish the MFA check, then try again. If Microsoft does not ask for one, add an MFA method to your account first (your account page > Security info).";

/// What to say of Azure's whole answer when it refused for lack of MFA.
pub(crate) fn mfa_refusal(answer: &str) -> Option<&'static str> {
    let refused = ["RequestDisallowedByPolicy", "RequestDisallowedByAzure"].iter().any(|code| answer.contains(code));
    let answer = answer.to_ascii_lowercase();
    (refused && ["multi-factor", "multifactor", "mfa"].iter().any(|word| answer.contains(word))).then_some(MFA_NEEDED)
}

const RETIRED_API: &str = "Azure no longer takes the API version this version of the app uses for it: on App settings, choose Check for updates, then try again.";

/// One readable sentence from an API error, without URLs, paths or JSON,
/// and with the next action for a refused sign-in, a missing permission or
/// throttling.
pub fn summarize_error(error: &str) -> String {
    if let Some((before, status, code, message)) = api_failure(error) {
        // An older record kept Microsoft's JSON answer whole.
        let message = match message.find("\"message\":\"") {
            Some(at) if message.starts_with('{') => message[at + 11..].split('"').next().unwrap_or(message),
            _ => message,
        };
        let (core, details) = match message.split_once(" Details: ") {
            Some((core, details)) => (core, Some(details)),
            None => (message, None),
        };
        let first = first_sentence(core);
        let what = if first.is_empty() { if code.is_empty() { String::new() } else { format!(" ({code})") } } else { format!(": {first}") };
        // Only these 403s mean a missing permission: others (an Azure Policy
        // deny, a disabled subscription, Conditional Access) need what
        // Microsoft says, Details included.
        let permission = status == 403 && code != crate::api::NOT_FROM_MICROSOFT && (code.is_empty() || PERMISSION_CODES.iter().any(|c| c.eq_ignore_ascii_case(code)));
        // Azure often names the real reason in Details ("Details: SkuNotAvailable: ...").
        let inner = details.and_then(|d| d.split_once(':')).map(|(c, _)| c.trim()).filter(|c| !c.contains(' '));
        let reason = if api_version_retired(code, message) {
            Some(RETIRED_API)
        } else if crate::api::unknown_address(code, message) {
            Some(MOVED)
        } else if let Some(mfa) = mfa_refusal(&format!("{code} {message}")) {
            Some(mfa)
        } else { known_reason(code).or_else(|| inner.and_then(known_reason)) };
        // The API layer adds its advice once it has tried again; an older
        // record carries only Microsoft's words.
        let busy = status == 409 && (error.contains(crate::api::BUSY_ADVICE) || crate::api::busy_conflict(409, message));
        let mut text = match status {
            // A proxy's page: the client words it with what to do.
            _ if code == crate::api::NOT_FROM_MICROSOFT => core.to_owned(),
            // The client says until when.
            _ if code == crate::api::ASKED_TO_WAIT => message.to_owned(),
            // The client already words a refused token with what to do.
            401 if code == "SignInRejected" => message.to_owned(),
            401 => format!("Microsoft refused the sign-in (401){what}. Choose Sign in again on Connect, then Continue hydrating."),
            // Azure's own refusal: Global Administrator is not an Azure role,
            // and setting up the tenant again does not change it.
            403 if ["AuthorizationFailed", "LinkedAuthorizationFailed"].iter().any(|c| c.eq_ignore_ascii_case(code)) => format!(
                "Microsoft refused this (403){what}. Your account may not do this in the Azure subscription: Global Administrator is not enough for Azure, you need the Owner role on the subscription. Ask a subscription Owner to add you (Azure portal > Subscriptions > the lab subscription > Access control (IAM) > Add role assignment > Owner), then choose Continue hydrating."
            ),
            403 if permission => format!("Microsoft refused this (403){what}. Your account or the lab app lacks a permission: check that your account holds the roles the step names, or choose Set up this tenant again on Connect, then Continue hydrating."),
            // The reason in the app's words first, as its own sentence the
            // window translates; Microsoft's answer after it as evidence.
            _ if reason.is_some() && code != crate::api::NOT_FROM_MICROSOFT => {
                let answer = match (code.is_empty(), first.is_empty()) {
                    (true, true) => format!("Microsoft answered {status}."),
                    (true, false) => format!("Microsoft answered {status}: {first}."),
                    (false, true) => format!("Microsoft answered {status} ({code})."),
                    (false, false) => format!("Microsoft answered {status} ({code}): {first}."),
                };
                [reason.unwrap_or_default(), answer.as_str()].join(" ")
            }
            403 if first.is_empty() => format!("Microsoft refused this (403, {code})."),
            403 => format!("Microsoft refused this (403, {code}): {first}."),
            429 => "Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose Continue hydrating.".to_owned(),
            409 if busy => {
                "Microsoft answered 409 because it was still busy with other changes in this tenant, after the app tried again for a few minutes: wait a few minutes, then choose Continue hydrating.".to_owned()
            }
            _ => format!("Microsoft answered {status}{what}."),
        };
        if let Some(details) = details.filter(|_| !([401, 429].contains(&status) || permission || busy)) {
            // Cut at a word, and shown as cut, so it never ends in half a word.
            let cut = details.chars().count() > 240;
            let mut details: String = details.chars().take(240).collect();
            if cut {
                if let Some(at) = details.rfind(' ') {
                    details.truncate(at);
                }
            }
            text = format!("{} Details: {}", text, details.trim_end_matches(['.', ',', ';', ':']));
            text.push(if cut { '…' } else { '.' });
        }
        // The caller's words end as a sentence of their own, so each part translates.
        let before = before.trim_end_matches(':').trim_end();
        return match before.chars().last() {
            None => text,
            Some('.' | '!' | '?') => format!("{before} {text}"),
            Some(_) => format!("{before}. {text}"),
        };
    }
    // Not an API failure and no JSON: already the app's own words, with the next step.
    if !error.contains("\"message\":\"") && !(error.contains(" returned ") && error.contains('{')) {
        return error.to_owned();
    }
    let message = error
        .find("\"message\":\"")
        .map(|at| &error[at + 11..])
        .and_then(|rest| rest.split('"').next())
        .unwrap_or(error);
    let status = ["400", "401", "403", "404", "409", "429", "500", "503"].iter().find(|code| error.contains(&format!("returned {code}")));
    let first = first_sentence(message);
    match status {
        Some(code) if first != error => format!("Microsoft answered {code}: {first}."),
        _ => format!("{first}."),
    }
}

/// The network or the sign-in is gone: every further request would wait and
/// fail the same way. Only Microsoft sign-in (no address in the message) or
/// Microsoft Graph not answering means the network is gone. Any other
/// address (Azure behind a proxy the app cannot use, Exchange, a lab
/// resource's new name still reaching DNS) stops just its step; a real loss
/// shows at the next Graph call. The same for the sign-in: only Microsoft
/// Graph's ends everything, whether it ended, is blocked (Conditional
/// Access), or its app registration is gone. A sign-in that ended for Foundry, Azure or
/// Exchange fails just what needs it, so a Dehydrate still removes the rest
/// (the billable resource group among it).
pub(crate) fn access_lost(error: &str) -> bool {
    let unreachable = error.find("Microsoft could not be reached").is_some_and(|at| match error[at..].split_once(" at https://") {
        None => true,
        Some((_, host)) => host.starts_with("graph.microsoft.com") || host.starts_with("login.microsoftonline.com"),
    });
    unreachable
        || error.starts_with(crate::auth::NETWORK_PREFIX)
        || error.contains("You were signed out")
        || error.contains(r"Microsoft refused the sign-in token for https://graph.microsoft.com")
        || error.contains(&format!("{} for Microsoft Graph", crate::auth::SIGN_IN_AGAIN))
        || crate::auth::graph_blocked(error)
        || crate::auth::is_app_missing(error)
}
