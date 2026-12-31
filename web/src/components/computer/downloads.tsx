import { Download, PackageX } from "lucide-react";
import { CopyButton, Empty, Notice } from "@/components/common";
import { FromServer } from "@/components/native/shared";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { useApi } from "@/lib/api";
import { bytes } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";

type Files = { version: string | null; signed: boolean; files: { name: string; size: number; sha256: string }[]; releases: string };
const about: Record<string, { label: string; hint: string }> = {
  "HKCUA-Setup-x64.exe": { label: mark("Setup (recommended)"), hint: mark("Installs for the current user without administrator rights, with an entry in the Start menu.") },
  "HKCUA-Portable-x64.zip": { label: mark("Portable"), hint: mark("Unpack it anywhere. Its settings stay in the same folder.") },
  "HKCUA.exe": { label: mark("Program only"), hint: mark("The one file that both of the others contain.") },
  "SHA256SUMS.txt": { label: mark("Checksums"), hint: mark("To check the downloads.") },
};

export function Downloads() {
  const { t } = useI18n();
  const q = useApi<Files>("/computers/downloads");
  const steps = [
    t("Download the setup on the Windows computer and run it."),
    t("Windows may say that it does not know the publisher. Choose More info, then Run anyway."),
    t("The window of the agent opens. In this dashboard, press Add a computer."),
    t("Enter the hub address and the code in the window of the agent."),
    t("Press Connect. The computer appears here within seconds."),
    t("Check the limits under Permissions. The agent stays next to the clock, and Ctrl+Alt+F12 stops it at any time."),
  ];
  return (
    <FromServer query={q}>
      {(d) => (
        <div className="space-y-4">
          <Card>
            <CardHeader title={t("Agent for Windows 10 and 11 (x64)")} hint={t("One program. It needs no Python, Node.js, Docker or AI model.")}>
              {d.version && <Badge>{t("Version {v}", { v: d.version })}</Badge>}
            </CardHeader>
            {d.files.length ? (
              <ul className="mt-3 divide-y border-t">
                {d.files.map((f) => (
                  <li key={f.name} className="flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3">
                    <div className="min-w-0 flex-1 basis-64">
                      <p className="text-sm font-medium">{t(about[f.name]?.label ?? f.name)}</p>
                      <p className="text-[13px] text-muted-foreground">{about[f.name] && t(about[f.name]!.hint)}</p>
                      <p className="flex items-center gap-1 text-xs text-muted-foreground">
                        <span className="ltr min-w-0 truncate font-mono" title={f.sha256}>
                          SHA-256 {f.sha256}
                        </span>
                        <CopyButton text={f.sha256} />
                      </p>
                    </div>
                    <Button asChild size="sm" variant={f.name.includes("Setup") ? "default" : "outline"}>
                      <a href={`/api/v1/computers/downloads/${f.name}`} download={f.name}>
                        <Download /> <span className="ltr">{f.name}</span> <span className="opacity-80">{bytes(f.size)}</span>
                      </a>
                    </Button>
                  </li>
                ))}
              </ul>
            ) : (
              <Empty icon={PackageX} title={t("This hub was built without the agent")}>
                <p>{t("Released versions of the hub contain it. You also find it with the hub's releases.")}</p>
                <Button asChild variant="outline">
                  <a href={d.releases} target="_blank" rel="noreferrer">
                    {t("Open the releases")}
                  </a>
                </Button>
              </Empty>
            )}
          </Card>
          <Card className="p-4">
            <h2 className="text-sm font-semibold">{t("Install it in six steps")}</h2>
            <ol className="mt-2 list-decimal space-y-1.5 ps-5 text-sm">
              {steps.map((s) => (
                <li key={s}>{s}</li>
              ))}
            </ol>
          </Card>
          {!!d.files.length && !d.signed && <Notice>{t("This agent has no signature, so computers cannot update it by themselves. Run the new setup on the computer to update. Settings and pairing stay.")}</Notice>}
        </div>
      )}
    </FromServer>
  );
}
