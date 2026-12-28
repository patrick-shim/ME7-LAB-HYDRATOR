import { t } from "../i18n";
import { Icon, openLink, useCopy } from "../ui";
import { KeyText } from "../components/KeyText";
import type { ExposureHost } from "../types";

/** The hosts that open on the internet but not on this computer, by the name its DNS server has to ask public DNS for. */
export function notHere(hosts: ExposureHost[]): { forward: string; hosts: string[] }[] {
  const groups = new Map<string, string[]>();
  for (const { host, opens } of hosts) if (opens?.state === "notHere") groups.set(opens.forward, [...(groups.get(opens.forward) ?? []), host]);
  return [...groups].map(([forward, names]) => ({ forward, hosts: names }));
}

/** Which of the lab's web apps do not open, why, and what puts it right. */
export function OpeningProblems({ hosts }: { hosts: ExposureHost[] }) {
  const { copied, refused, copy } = useCopy();
  return <>
    {notHere(hosts).map(group => {
      const line = `server=/${group.forward}/1.1.1.1`;
      return <div key={group.forward} className="notice turn opening" role="status"><Icon name="warning" size={17} /><div>
        <strong>{t("{hosts}: open on the internet, but not on this computer.", { hosts: group.hosts.join(", ") })}</strong>
        <KeyText as="p">{t("The DNS server of this network does not know the name. It probably answers for your domain itself, as Pi-hole or a company's server does. Let it ask public DNS for {name}. In Pi-hole, add this dnsmasq line; on another server, a conditional forwarder.", { name: group.forward })}</KeyText>
        <div className="opening-line"><code>{line}</code><button className="button small" onClick={() => copy(line, line)}>{copied === line ? t("Copied") : t("Copy")}</button>
          {refused === line && <span className="faint" role="status">{t("This computer did not allow copying. Select the text and copy it yourself.")}</span>}</div>
        <KeyText as="p">{t("Then choose Read again. Perception and Defender EASM look from the internet, so this does not stop them.")}</KeyText>
      </div></div>;
    })}
    {hosts.filter(host => host.opens?.state === "wrong").map(({ host, opens }) => <div key={host} className="notice turn" role="status"><Icon name="warning" size={17} /><KeyText as="div">
      <strong>{t("{host} does not show its page.", { host })}</strong> <span title={opens!.why}>{t("Something else answers there. Choose Check now on Hydrate, then Continue hydrating.")}</span></KeyText></div>)}
  </>;
}

/** Whether the host opens, beside its name. */
export function OpensChip({ row, onError }: { row: ExposureHost; onError: (value: unknown) => void }) {
  if (!row.opens) return null;
  const { state, why } = row.opens;
  if (state === "here") return <button className="link-button" onClick={() => openLink(`https://${row.host}`).catch(onError)}>{t("Open the site")}<Icon name="external" size={12} /></button>;
  if (state === "notHere") return <em className="chip turn"><Icon name="warning" size={12} />{t("Not on this computer")}</em>;
  if (state === "wrong") return <em className="chip bad"><Icon name="warning" size={12} />{t("Does not open")}</em>;
  return <em className="chip" title={why}><Icon name="clock" size={12} />{t("Could not be opened from here")}</em>;
}
