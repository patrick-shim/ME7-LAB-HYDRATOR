/**
 * What the things a lab made are called, as src-tauri/src/engine/naming.rs
 * has it: names are written the way a lab of today gets them, and the id
 * says whether the lab was built with those or, before 1.0.62, with the
 * earlier ones.
 */
const WORDS: [today: string, earlier: string][] = [["me7lab-adm-noexpire", "e7lab-admin-noexpire"], ["me7lab", "e7lab"], ["ME7 Lab", "E7 Lab"], ["ME7 lab", "E7 lab"], ["LAB-ME7", "LAB-E7"]];

/** Ids of today are the date and time, 261226-0930; earlier ones were longer or had letters. */
const today = (labId: string) => /^\d{6}-\d{4}$/.test(labId);

/** Whether the lab was built before 1.0.62 and keeps the names of then. */
export const hasEarlierNames = (labId: string) => !today(labId);

/** `text`, a name or anything that holds names, as this lab has it. */
export function named(labId: string, text: string): string {
  return today(labId) ? text : WORDS.reduce((names, [now, before]) => names.replaceAll(now, before), text);
}
