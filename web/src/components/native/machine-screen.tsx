import RFB from "@novnc/novnc";
import { ArrowLeft, Eye, Hand, Play, RotateCcw } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { Link, useParams } from "react-router";
import { PageHeader } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { ApiError, api, csrfToken, useApi } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { type Key, typeKeys } from "@/lib/keys";
import type { Target } from "@/lib/native";
import { FrameButton, type FrameState, ScreenFrame } from "./ScreenFrame";
import { ScreensRow } from "./screens-row";
import { FromServer } from "./shared";

/** The screen of one virtual machine on an ESXi host. */
export function MachineScreen() {
  const { id = "", vm = "" } = useParams();
  const { t } = useI18n();
  const q = useApi<Target>(`/native/targets/${id}`);
  const [name, setName] = useState("");
  return (
    <>
      <Link to={`/esxi/${id}?tab=machines`} className="mb-2 inline-flex items-center gap-1.5 text-sm text-muted-foreground hover:text-foreground">
        <ArrowLeft className="size-4 rtl:-scale-x-100" /> <bdi>{q.data?.name ?? t("Virtual machines")}</bdi>
      </Link>
      <PageHeader title={<span dir="auto">{name || t("Screen")}</span>} />
      <FromServer query={q}>
        {(x) =>
          x.config.screens ? (
            <Screen key={vm} target={x} vm={vm} onName={setName} />
          ) : (
            <Card className="px-4 py-1">
              <ScreensRow target={x} />
            </Card>
          )
        }
      </FromServer>
    </>
  );
}

type Look = { fit: boolean; move: boolean; watch: boolean };
function apply(r: RFB, l: Look) {
  r.scaleViewport = l.fit;
  r.clipViewport = !l.fit;
  r.dragViewport = !l.fit && l.move;
  r.viewOnly = l.watch;
}

function Screen({ target, vm, onName }: { target: Target; vm: string; onName: (name: string) => void }) {
  const { t } = useI18n();
  const box = useRef<HTMLDivElement>(null);
  const rfb = useRef<RFB | null>(null);
  const [state, setState] = useState<FrameState>("connecting");
  const [error, setError] = useState<{ code: string; message: string } | null>(null);
  const [round, setRound] = useState(0);
  const [look, setLook] = useState<Look>({ fit: true, move: false, watch: false });
  const [starting, setStarting] = useState(false);
  const now = useRef({ look, t, onName });
  useEffect(() => {
    now.current = { look, t, onName };
    if (rfb.current) apply(rfb.current, look);
  });
  const again = useCallback(() => {
    setState("connecting");
    setError(null);
    setRound((n) => n + 1);
  }, []);

  useEffect(() => {
    let gone = false;
    let socket: WebSocket | undefined;
    const over = (e: { code: string; message: string } | null) => {
      if (gone) return;
      setError((old) => old ?? e);
      setState("closed");
    };
    const start = async () => {
      try {
        const x = await api<{ id: string; name: string }>("POST", `/native/targets/${target.id}/machines/${encodeURIComponent(vm)}/screen`);
        if (gone) return;
        now.current.onName(x.name);
        const u = new URL(`/api/v1/native/screens/${x.id}/socket`, location.href);
        u.protocol = u.protocol === "https:" ? "wss:" : "ws:";
        const s = new WebSocket(u);
        socket = s;
        s.binaryType = "arraybuffer";
        s.onopen = () => s.send(JSON.stringify({ csrf: csrfToken() }));
        s.onclose = () => over({ code: "", message: now.current.t("The connection did not open. If the hub is behind a proxy, it must pass WebSockets on.") });
        // From here on the socket carries the screen and nothing else.
        s.onmessage = () => {
          const r = new RFB(box.current!, s, { shared: true });
          rfb.current = r;
          r.background = "transparent";
          apply(r, now.current.look);
          r.addEventListener("connect", () => {
            setState("open");
            r.focus({ preventScroll: true });
          });
          r.addEventListener("credentialsrequired", () => {
            over({ code: "", message: now.current.t("This machine has its own password for its screen, set in its VMware options. Remove it there first.") });
            r.disconnect();
          });
          r.addEventListener("securityfailure", (e) => over({ code: "", message: now.current.t("The host refused the screen: {reason}", { reason: String(e.detail?.reason ?? "") }) }));
          r.addEventListener("disconnect", () => {
            if (rfb.current === r) rfb.current = null;
            over(null);
          });
        };
      } catch (e) {
        over(e instanceof ApiError ? e : { code: "", message: String(e) });
      }
    };
    void start();
    return () => {
      gone = true;
      if (rfb.current) rfb.current.disconnect();
      else socket?.close();
      rfb.current = null;
    };
  }, [target.id, vm, round]);

  const lost = state === "closed" && !error;
  useEffect(() => {
    // A phone cuts the connection while another app is in front.
    if (!lost) return;
    const back = () => document.visibilityState === "visible" && again();
    document.addEventListener("visibilitychange", back);
    return () => document.removeEventListener("visibilitychange", back);
  }, [lost, again]);

  const key = (k: Key, down: boolean) => rfb.current?.sendKey(k.sym, k.code || null, down);
  const turnOn = async () => {
    setStarting(true);
    try {
      await api("POST", "/native/run", { op: "esxi_start_vm", params: { device_id: target.id, vm }, confirm: true });
      again();
    } catch (e) {
      setError(e instanceof ApiError ? e : { code: "", message: String(e) });
    } finally {
      setStarting(false);
    }
  };
  return (
    <ScreenFrame
      state={state}
      onKey={key}
      onText={(text) => typeKeys(text, key)}
      fit={look.fit}
      onFit={(fit) => setLook({ ...look, fit, move: !fit && matchMedia("(pointer: coarse)").matches })}
      focus={() => rfb.current?.focus({ preventScroll: true })}
      before={<Badge tone={state === "open" ? "good" : state === "closed" ? "bad" : "neutral"}>{state === "open" ? t("Connected") : state === "closed" ? t("Disconnected") : t("Connecting")}</Badge>}
      buttons={
        <>
          {!look.fit && (
            <FrameButton name={t("Move the picture")} on={look.move} onPress={() => setLook({ ...look, move: !look.move })}>
              <Hand />
            </FrameButton>
          )}
          <FrameButton name={t("Only watch")} on={look.watch} onPress={() => setLook({ ...look, watch: !look.watch })}>
            <Eye />
          </FrameButton>
        </>
      }
      status={
        state === "connecting" ? (
          <p>{t("Connecting")}</p>
        ) : state === "closed" ? (
          <>
            <p>{error?.message ?? t("The connection ended. That also happens when the machine is turned off.")}</p>
            <div className="flex flex-wrap justify-center gap-2">
              <Button variant="secondary" size="sm" onClick={again}>
                <RotateCcw /> {t("Connect again")}
              </Button>
              {error?.code === "wrong_state" && (
                <Button size="sm" busy={starting} onClick={() => void turnOn()}>
                  {!starting && <Play />} {t("Start the machine")}
                </Button>
              )}
            </div>
          </>
        ) : undefined
      }
    >
      <div ref={box} role="application" aria-label={t("Screen of the machine")} className="absolute inset-0" />
    </ScreenFrame>
  );
}
