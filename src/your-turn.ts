/** How long the steps a run leaves to you are gathered before you are told of them together. */
export const GATHER_MS = 5000;

/**
 * The steps a run that is still going leaves to you, told together and each
 * once in a run. A step done by then is not told, nor is any once the run has
 * ended: its end notice says what waits.
 */
export function yourTurn(tell: (stepIds: string[]) => void) {
  const told = new Set<string>();
  let waiting: string[] = [];
  let timer: ReturnType<typeof setTimeout> | undefined;
  return {
    step(id: string, needsYou: boolean) {
      if (!needsYou) { waiting = waiting.filter(step => step !== id); return; }
      if (told.has(id) || waiting.includes(id)) return;
      waiting.push(id);
      timer ??= setTimeout(() => {
        timer = undefined;
        const steps = waiting;
        waiting = [];
        steps.forEach(step => told.add(step));
        if (steps.length) tell(steps);
      }, GATHER_MS);
    },
    /** A run ended or another began. */
    reset() {
      clearTimeout(timer);
      timer = undefined;
      waiting = [];
      told.clear();
    },
  };
}
