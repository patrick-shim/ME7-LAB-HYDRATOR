import { AREA_BRAND, BrandIcon, STEP_BRAND } from "../brand/icons";
import { areaOf } from "../journey";
import { Icon } from "../ui";

/** A step's product icon (its area's when the step has none of its own). */
export function StepIcon({ stepId, size = 20 }: { stepId: string; size?: number }) {
  const brand = stepId in STEP_BRAND ? STEP_BRAND[stepId] : AREA_BRAND[areaOf(stepId)];
  return <span className="tl-brand">{brand ? <BrandIcon name={brand} size={size} /> : <Icon name={stepId === "perception" ? "sparkle" : "agents"} size={size - 2} />}</span>;
}
