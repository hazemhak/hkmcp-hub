import { TargetPage } from "@/components/native/detail";
import { ManagerPage } from "@/components/native/page";

export const SshManager = () => <ManagerPage manager="ssh" />;
export const WindowsManager = () => <ManagerPage manager="windows" />;
export const SshServer = () => <TargetPage manager="ssh" />;
export const WindowsComputer = () => <TargetPage manager="windows" />;
