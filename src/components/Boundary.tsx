import { Component, type ReactNode } from "react";
import { t } from "../i18n";
import { errorText, Icon } from "../ui";
import { KeyText } from "./KeyText";

/** What shows instead of its children when one of them fails while it is
 *  drawn. Without it, a single such failure leaves the whole window empty.
 *  `shows` names what is shown: the next page or lab gets its own try. */
export class Boundary extends Component<{ children: ReactNode; shows?: string; whole?: boolean }, { error: unknown }> {
  state: { error: unknown } = { error: null };
  static getDerivedStateFromError(error: unknown) { return { error: error ?? new Error() }; }

  componentDidUpdate(before: { shows?: string }) {
    if (this.state.error !== null && before.shows !== this.props.shows) this.setState({ error: null });
  }

  render() {
    const { error } = this.state;
    if (error === null) return this.props.children;
    const { whole } = this.props;
    return <div className={whole ? "boundary-whole" : undefined}>
      <div className="notice error" role="alert"><Icon name="warning" size={17} /><KeyText as="div">
        <strong>{whole ? t("The window could not be shown.") : t("This page could not be shown.")}</strong>{" "}
        {t("Nothing in your tenant changed because of this, and a lab run goes on. If it happens again, please report it with this text:")} <code>{errorText(error)}</code>
        <div className="form-actions"><button className="button small" onClick={() => whole ? window.location.reload() : this.setState({ error: null })}><Icon name="refresh" size={13} />{whole ? t("Open the window again") : t("Show the page again")}</button></div>
      </KeyText></div>
    </div>;
  }
}
