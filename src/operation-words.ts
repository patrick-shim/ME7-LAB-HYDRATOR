import { english, t, tx } from "./i18n";

/**
 * How an operation is spoken of. The engine names what runs by what it does
 * now ("Dehydrating lab 261227-1054"), which reads well while it runs and not
 * in a sentence about its start or its end.
 */
export interface OperationWords {
  /** Its name in the window's language: "Dehydrate of lab 261227-1054". */
  name: string;
  /** The log's lines at its start and at its end, in English as the log is kept: tx() shows them translated. */
  began: string;
  over: string;
}

/** What the engine adds to an operation of another app window or the command line. */
const ELSEWHERE = / in another app window or on the command line$/;

/** Every operation the engine names, whole sentences each: a sentence put together from parts reads wrong in Korean and Japanese. */
const OPERATIONS: { label: RegExp; words: (value: string) => OperationWords }[] = [
  { label: /^Hydrating lab (\S+)$/, words: lab => ({ name: t("Hydrate of lab {lab}", { lab }), began: english("Hydrate of lab {0} started.", lab), over: english("Hydrate of lab {0} ended.", lab) }) },
  { label: /^Dehydrating lab (\S+)$/, words: lab => ({ name: t("Dehydrate of lab {lab}", { lab }), began: english("Dehydrate of lab {0} started.", lab), over: english("Dehydrate of lab {0} ended.", lab) }) },
  { label: /^Removing billable resources of lab (\S+)$/, words: lab => ({ name: t("Removal of the billable resources of lab {lab}", { lab }), began: english("Removal of the billable resources of lab {0} started.", lab), over: english("Removal of the billable resources of lab {0} ended.", lab) }) },
  { label: /^Removing the Active Directory of lab (\S+)$/, words: lab => ({ name: t("Removal of the Active Directory of lab {lab}", { lab }), began: english("Removal of the Active Directory of lab {0} started.", lab), over: english("Removal of the Active Directory of lab {0} ended.", lab) }) },
  { label: /^Looking for leftovers of lab (\S+)$/, words: lab => ({ name: t("Search for leftovers of lab {lab}", { lab }), began: english("Search for leftovers of lab {0} started.", lab), over: english("Search for leftovers of lab {0} ended.", lab) }) },
  { label: /^Removing leftovers of lab (\S+)$/, words: lab => ({ name: t("Removal of the leftovers of lab {lab}", { lab }), began: english("Removal of the leftovers of lab {0} started.", lab), over: english("Removal of the leftovers of lab {0} ended.", lab) }) },
  { label: /^Removing the objects of lab (\S+)$/, words: lab => ({ name: t("Removal of the objects of lab {lab}", { lab }), began: english("Removal of the objects of lab {0} started.", lab), over: english("Removal of the objects of lab {0} ended.", lab) }) },
  { label: /^Removing the tenant setup of lab (\S+)$/, words: lab => ({ name: t("Removal of the tenant setup of lab {lab}", { lab }), began: english("Removal of the tenant setup of lab {0} started.", lab), over: english("Removal of the tenant setup of lab {0} ended.", lab) }) },
  { label: /^Resetting the Perception scenario of lab (\S+)$/, words: lab => ({ name: t("Reset of the Perception scenario of lab {lab}", { lab }), began: english("Reset of the Perception scenario of lab {0} started.", lab), over: english("Reset of the Perception scenario of lab {0} ended.", lab) }) },
  { label: /^Putting the WAF policy of lab (\S+) back as it started$/, words: lab => ({ name: t("Reset of the WAF policy of lab {lab}", { lab }), began: english("Reset of the WAF policy of lab {0} started.", lab), over: english("Reset of the WAF policy of lab {0} ended.", lab) }) },
  { label: /^Sending Perception signals for lab (\S+)$/, words: lab => ({ name: t("Sending the Perception signals of lab {lab}", { lab }), began: english("Sending the Perception signals of lab {0} started.", lab), over: english("Sending the Perception signals of lab {0} ended.", lab) }) },
  { label: /^Sending Active Directory signals for lab (\S+)$/, words: lab => ({ name: t("Sending the Active Directory signals of lab {lab}", { lab }), began: english("Sending the Active Directory signals of lab {0} started.", lab), over: english("Sending the Active Directory signals of lab {0} ended.", lab) }) },
  { label: /^Setting up the weak spots of the Active Directory of lab (\S+) again$/, words: lab => ({ name: t("New set-up of the Active Directory weak spots of lab {lab}", { lab }), began: english("New set-up of the Active Directory weak spots of lab {0} started.", lab), over: english("New set-up of the Active Directory weak spots of lab {0} ended.", lab) }) },
  { label: /^Working in the Microsoft Defender portal$/, words: () => ({ name: t("Work in the Microsoft Defender portal"), began: english("Work in the Microsoft Defender portal started."), over: english("Work in the Microsoft Defender portal ended.") }) },
  { label: /^Installing update (\S+)$/, words: version => ({ name: t("Installation of update {version}", { version }), began: english("Installation of update {0} started. The app restarts by itself.", version), over: english("Installation of update {0} ended.", version) }) },
  // Held for a moment only, so this window meets them just when another one or the command line runs them.
  { label: /^Changing the power of lab (\S+)'s VM$/, words: lab => ({ name: t("Power change of lab {lab}'s VM", { lab }), began: english("Power change of lab {0}'s VM started.", lab), over: english("Power change of lab {0}'s VM ended.", lab) }) },
  { label: /^(?:Checking|Confirming) a step of lab (\S+)$/, words: lab => ({ name: t("Check of a step of lab {lab}", { lab }), began: english("Check of a step of lab {0} started.", lab), over: english("Check of a step of lab {0} ended.", lab) }) },
  { label: /^Forgetting lab (\S+) on this computer$/, words: lab => ({ name: t("Removal of lab {lab} from this computer's list", { lab }), began: english("Removal of lab {0} from this computer's list started.", lab), over: english("Removal of lab {0} from this computer's list ended.", lab) }) },
  { label: /^Starting a new lab after lab (\S+)$/, words: lab => ({ name: t("Preparation of a new lab after lab {lab}", { lab }), began: english("Preparation of a new lab after lab {0} started.", lab), over: english("Preparation of a new lab after lab {0} ended.", lab) }) },
];

/** The words for an operation, from the engine's own label. */
export function operationWords(label: string): OperationWords {
  const elsewhere = ELSEWHERE.test(label);
  const plain = label.replace(ELSEWHERE, "").replace(/ \(started [\d:]+\)$/, "");
  for (const { label: pattern, words } of OPERATIONS) {
    const match = pattern.exec(plain);
    if (!match) continue;
    const said = words(match[1] ?? "");
    return elsewhere ? { ...said, began: `${said.began} ${english("It runs in another app window or on the command line.")}` } : said;
  }
  // An operation of another version of the app, which this one does not know.
  return { name: tx(label), began: english("An operation started: {0}.", label), over: english("An operation ended: {0}.", label) };
}
