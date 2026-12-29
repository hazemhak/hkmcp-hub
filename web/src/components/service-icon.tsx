import {
  type SimpleIcon, siAirtable, siAsana, siAtlassian, siBox, siBuildkite, siCalendly, siClickup, siCloudflare, siDropbox, siEgnyte, siFigma, siGithub, siGitlab, siGmail, siGoogle, siGooglecalendar, siGooglechat, siGoogledocs, siGoogledrive,
  siGooglesheets, siGoogleslides, siGoogletasks, siGrafana, siHomeassistant, siHubspot, siHuggingface, siIntercom, siLinear, siMake, siMiro, siMixpanel, siNeon, siNetlify, siNotion, siPaypal, siPlanetscale, siPosthog, siSemrush, siSentry,
  siSquare, siStripe, siSupabase, siTodoist, siVercel, siWebflow, siWix, siWordpress, siZapier, siZoom, siBrex, siBuffer, siCaldotcom, siCloudinary, siCoda, siEvernote, siPostman, siRailway, siShortcut, siTicktick, siTypeform, siBetterstack, siSanity, siContentful, siClickhouse, siDatadog,
} from "simple-icons";
import { cn } from "@/lib/utils";

/** Service logos, built into the dashboard so that no request leaves for them. Services without one show a letter. */
const icons: Record<string, SimpleIcon> = {
  airtable: siAirtable, asana: siAsana, atlassian: siAtlassian, box: siBox, buildkite: siBuildkite, calendly: siCalendly, clickup: siClickup, cloudflare: siCloudflare, dropbox: siDropbox, egnyte: siEgnyte, figma: siFigma, github: siGithub,
  gitlab: siGitlab, gmail: siGmail, "google-calendar": siGooglecalendar, "google-chat": siGooglechat, "google-docs": siGoogledocs, "google-drive": siGoogledrive, "google-people": siGoogle, "google-sheets": siGooglesheets,
  "google-slides": siGoogleslides, "google-tasks": siGoogletasks, grafana: siGrafana, "home-assistant": siHomeassistant, hubspot: siHubspot, huggingface: siHuggingface, intercom: siIntercom, linear: siLinear, make: siMake, miro: siMiro,
  mixpanel: siMixpanel, neon: siNeon, netlify: siNetlify, notion: siNotion, paypal: siPaypal, planetscale: siPlanetscale, posthog: siPosthog, semrush: siSemrush, sentry: siSentry, square: siSquare, stripe: siStripe, supabase: siSupabase,
  todoist: siTodoist, vercel: siVercel, webflow: siWebflow, wix: siWix, wordpress: siWordpress, zapier: siZapier, zoom: siZoom, brex: siBrex, buffer: siBuffer, "cal-com": siCaldotcom, cloudinary: siCloudinary, coda: siCoda, evernote: siEvernote, google: siGoogle, postman: siPostman, railway: siRailway, shortcut: siShortcut, ticktick: siTicktick, typeform: siTypeform, "better-stack": siBetterstack, sanity: siSanity, contentful: siContentful, clickhouse: siClickhouse, datadog: siDatadog,
};

export function ServiceIcon({ id, name, className }: { id: string | null; name: string; className?: string }) {
  const icon = id ? icons[id] : undefined;
  return (
    <span aria-hidden className={cn("grid size-10 shrink-0 place-items-center rounded-lg border bg-white text-base font-semibold text-neutral-700", className)}>
      {icon ? (
        <svg viewBox="0 0 24 24" className="size-5" fill={`#${icon.hex}`}>
          <path d={icon.path} />
        </svg>
      ) : (
        [...name.trim()][0]?.toUpperCase()
      )}
    </span>
  );
}
