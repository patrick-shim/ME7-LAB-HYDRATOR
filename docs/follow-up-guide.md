# Follow-up guide: the parts you finish by hand

The app builds the lab end to end where Microsoft offers an API. A few settings exist only in an admin portal. For each one, this guide gives the exact clicks, what you should see when it's done, and how the app checks it. In the app these steps show as **Your turn**, with the same instructions and an **Open portal** button.

Sign in to the portals as the lab tenant's admin account. On Windows the app opens them in the Edge profile signed in to the lab tenant.

## Defender for Endpoint onboarding policy (only if the app's API call is refused)

The app creates the "Auto from connector" EDR policy itself, and if that is refused it copies an existing one. You only need these steps if the step shows **Your turn** with the reason the API gave.

1. Intune admin center > **Endpoint security** > **Endpoint detection and response** > **Create policy**.
2. Platform **Windows**, profile **Endpoint detection and response** > **Create**.
3. Name it `E7 Lab <id> EDR onboarding`.
4. Set **Microsoft Defender for Endpoint client configuration package type** to **Auto from connector**.
5. Assign it to `LAB-E7-<id>` and choose **Create**.
6. In the app, choose **Verify**.

**Done when:** the policy is assigned to the lab group. Within about 30 minutes the VM shows in Defender > **Assets** > **Devices**, and the `Sense` service runs on it. To speed this up, run **Sync** on the VM: Settings > Accounts > Access work or school > Info.

## Connect the workspace to the Defender portal

**Do it for me** does this in the app's Defender window. If you prefer the portal:

1. Defender portal > **System** > **Settings** > **Microsoft Sentinel** > **Connect a workspace**.
2. Pick `law-e7lab-<id>`.
3. Choose **Connect and set as primary** only if the tenant has no primary workspace yet.

**Done when:** the workspace shows **Connected**. The Defender XDR connector appears on the workspace a few minutes later, and that is what **Verify** checks.

## Defender unified RBAC

1. Defender portal > **Permissions** > **Microsoft Defender XDR** > **Roles** > **Workloads settings**.
2. Activate at least **Endpoints**.

**Done when:** the workload shows **Active**.

## Microsoft Perception

1. Defender portal > **Perception** > **Set up Perception**.
2. Review the cost estimate, then **Enable pay as you go**. Bill it to the lab subscription and `rg-e7lab-<id>`.
3. Pick only the agents you want; billing is per agent outcome.
4. Give `lab-analyst` run and view access.

**Done when:** Perception lists your agents as running. The app then finds the pay-as-you-go entitlement itself.

## Global Secure Access

The app activates Global Secure Access, enables the Microsoft and Internet traffic profiles, and installs the client on the VM through an Intune script. If your account lacks Global Secure Access Administrator, do the first part in the Entra admin center:

1. **Global Secure Access** > **Get started** > **Activate**.
2. **Connect** > **Traffic forwarding**: turn on **Microsoft traffic profile** and **Internet access profile**.

**Done when:** on the VM, the Global Secure Access client icon in the system tray shows **Connected**. The app checks the Intune script's run status for the VM.

## Not automated yet

These are the next recipes in the plan. Each moves out of this section as it ships.

| Feature | Where to start in the portal |
| --- | --- |
| Purview DSPM for AI | Purview portal > **Solutions** > **DSPM for AI** > **Recommendations** |
| Microsoft Foundry | ai.azure.com > **Create project** in the lab subscription and resource group |
| Agent 365 and Entra Agent ID | Microsoft 365 admin center > **Agents**; Entra admin center > **Agent ID** |
