import { TargetPage } from "@/components/native/detail";
import { ManagerPage } from "@/components/native/page";

export const SshManager = () => <ManagerPage manager="ssh" />;
export const WindowsManager = () => <ManagerPage manager="windows" />;
export const SshServer = () => <TargetPage manager="ssh" />;
export const WindowsComputer = () => <TargetPage manager="windows" />;
export const EsxiManager = () => <ManagerPage manager="esxi" />;
export const EsxiHost = () => <TargetPage manager="esxi" />;
export const SynologyManager = () => <ManagerPage manager="synology" />;
export const SynologyNas = () => <TargetPage manager="synology" />;
