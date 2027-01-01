import { bytes, number } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import type { Manager } from "@/lib/native";
import { Facts } from "./shared";

/** What the hub found out about a machine. */
export function SystemFacts({ manager, facts: f, short }: { manager: Manager; facts: Record<string, any>; short?: boolean }) {
  const { t } = useI18n();
  const yes = (v: unknown) => (v ? t("Yes") : t("No"));
  if (manager === "esxi" || manager === "synology")
    return (
      <Facts
        items={[
          [t("Product"), f.os],
          [t("Computer model"), f.model],
          [t("Version"), f.version],
          [t("Build"), f.build],
          [t("Serial number"), f.serial],
          [t("Installed RAM"), f.memory && bytes(f.memory)],
          [t("License"), f.license?.name],
          [t("Account is an administrator"), f.administrator == null ? null : yes(f.administrator)],
          [t("Functions found"), f.apis && number(f.apis)],
        ]}
      />
    );
  const common: [string, React.ReactNode][] =
    manager === "ssh"
      ? [
          [t("Computer name"), f.computer],
          [t("Operating system"), f.os],
          [t("Kernel"), f.kernel],
          [t("Architecture"), f.architecture],
          [t("Computer model"), f.model],
          [t("Account"), f.account],
          [t("Is root"), yes(f.root)],
          [t("File transfer (SFTP)"), f.sftp ? t("Available") : t("Not available")],
        ]
      : [
          [t("Computer name"), f.computer],
          [t("Operating system"), f.os],
          [t("Windows version"), f.version],
          [t("Build number"), f.build],
          [t("Architecture"), f.architecture],
          [t("PowerShell"), f.powershell],
          [t("PowerShell 7 installed"), yes(f.pwsh)],
          [t("Account"), f.account],
          [t("Administrator rights"), yes(f.admin)],
          [t("File transfer (SFTP)"), f.sftp ? t("Available") : t("Not available")],
        ];
  const more: [string, React.ReactNode][] =
    manager === "ssh"
      ? [
          [t("Processor model"), f.processor],
          [t("Logical processors"), f.threads && number(f.threads)],
        ]
      : [
          [t("Windows edition"), f.edition],
          [t("Domain"), f.domain],
          [t("Manufacturer"), f.manufacturer],
          [t("Computer model"), f.model],
          [t("Processor model"), f.processor],
          [t("Physical cores"), f.cores && number(f.cores)],
          [t("Logical processors"), f.threads && number(f.threads)],
          [t("Installed RAM"), f.memory && bytes(f.memory)],
          ["WinGet", f.winget ? t("Available") : t("Not available")],
        ];
  return <Facts items={short ? common : [...common, ...more]} />;
}
