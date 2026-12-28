/** What the pages read about a lab, and when they read it again. */

import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { keepRead, recallRead } from "./kept";
import { useOneRead } from "./one-read";
import { desktop, engineError } from "./ui";
import type { DesktopAccess, LabProfile, LabStatus, Operation, ScenarioView } from "./types";

const EVERY_MS = 30_000;
/** A VM read this short a time ago still shows when you come back to a page, until the new answer is there. */
const VM_KEPT_MS = 5 * 60_000;

/**
 * The lab's record on this computer (no sign-in needed). Read again while a
 * run of this lab goes on and once more when it ends: the personas, the agent
 * and the recorded changes are what it makes.
 */
export function useLabStatus(lab: LabProfile, operation: Operation | null) {
  const [status, setStatus] = useState<LabStatus | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const running = !!operation && operation.labId === lab.labId;
  const read = useOneRead(useCallback(async () => {
    try { setStatus(await invoke<LabStatus>("lab_status", { labId: lab.labId })); setProblem(null); }
    catch (value) { setProblem(engineError(value)); }
  }, [lab.labId]));
  useEffect(() => {
    void read();
    if (!running) return;
    const timer = setInterval(() => void read(true), EVERY_MS);
    return () => clearInterval(timer);
  }, [running, read]);
  return { status, problem, read };
}

/**
 * The lab VM as Azure and Azure Virtual Desktop see it, every 30 seconds.
 * Read even with the VM option off: a VM from an earlier run still costs money.
 */
export function useLabVm(lab: LabProfile, signedIn: boolean) {
  const [vm, setVm] = useState<DesktopAccess | undefined>(() => signedIn ? recallRead<DesktopAccess>(`vm.${lab.labId}`, VM_KEPT_MS)?.value : undefined);
  const [problem, setProblem] = useState<string | null>(null);
  const [reading, setReading] = useState(false);
  const read = useOneRead(useCallback(async () => {
    if (!signedIn) return;
    setReading(true);
    try {
      const answer = await invoke<DesktopAccess>("vm_access", { labId: lab.labId });
      keepRead(`vm.${lab.labId}`, answer);
      setVm(answer); setProblem(null);
    }
    catch (value) { setProblem(engineError(value)); }
    finally { setReading(false); }
  }, [signedIn, lab.labId]));
  useEffect(() => {
    void read();
    const timer = setInterval(() => void read(true), EVERY_MS);
    return () => clearInterval(timer);
  }, [signedIn, read]);
  return { vm, problem, reading, read };
}

/** What the lab gives Perception (no sign-in needed), read again when a run starts or ends: it may have built the scenario or sent signals. */
export function useScenario(lab: LabProfile, operation: Operation | null) {
  const [view, setView] = useState<ScenarioView | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const running = !!operation;
  const read = useOneRead(useCallback(async () => {
    if (!desktop) return;
    try { setView(await invoke<ScenarioView>("scenario_view", { labId: lab.labId })); setProblem(null); }
    catch (value) { setProblem(engineError(value)); }
  }, [lab.labId]));
  useEffect(() => { void read(); }, [read, running, lab.options]);
  return { view, problem, read };
}
