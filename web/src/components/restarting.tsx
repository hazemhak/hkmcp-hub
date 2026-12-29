import { LoaderCircle } from "lucide-react";
import { useEffect, useState } from "react";
import { waitForHub } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { Notice } from "./common";
import { Button } from "./ui/button";

/** Shown while the hub restarts. Loads the page again once it answers. */
export function RestartScreen({ update = false }: { update?: boolean }) {
  const { t } = useI18n();
  const [late, setLate] = useState(false);
  useEffect(() => {
    let gone = false;
    // The old process still answers for a moment, so only a newer start time counts.
    void waitForHub(Date.now() - 500, update ? 240 : 90).then((ok) => {
      if (gone) return;
      if (ok) window.location.reload();
      else setLate(true);
    });
    return () => {
      gone = true;
    };
  }, [update]);
  return (
    <div className="mx-auto max-w-md space-y-4 pt-20 text-center" role="status">
      {late ? (
        <Notice tone="warning">{t("The hub has not come back at this address. If you changed or restored network settings, it may now be at another one.")}</Notice>
      ) : (
        <>
          <LoaderCircle className="mx-auto size-7 animate-spin text-primary" />
          <p className="font-medium">{update ? t("The update is being installed") : t("The hub is restarting")}</p>
          <p className="text-sm text-muted-foreground">{t("This page comes back by itself.")}</p>
        </>
      )}
      <Button variant="outline" onClick={() => window.location.reload()}>
        {t("Load the page again")}
      </Button>
    </div>
  );
}
