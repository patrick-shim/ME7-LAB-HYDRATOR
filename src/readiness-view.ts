import type { ReadinessCheck, ScenarioId } from "./types";

export type StatusFilter = "all" | "missing" | "unverified" | "ready";

export function isUnverified(check: ReadinessCheck): boolean {
  return check.status === "permission_required" || check.status === "manual_check" || check.status === "unknown";
}

export function checksForScenario(checks: ReadinessCheck[], scenario: ScenarioId | "all"): ReadinessCheck[] {
  return checks.filter(check => scenario === "all" || check.scenarios.includes(scenario));
}

export function countsForChecks(checks: ReadinessCheck[]) {
  return {
    all: checks.length,
    missing: checks.filter(check => check.status === "missing").length,
    unverified: checks.filter(isUnverified).length,
    ready: checks.filter(check => check.status === "ready").length,
  };
}

export function filterChecks(checks: ReadinessCheck[], filter: StatusFilter): ReadinessCheck[] {
  return checks.filter(check => filter === "all" || (filter === "unverified" ? isUnverified(check) : check.status === filter));
}
