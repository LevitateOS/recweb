// Sizes, times and lists in the words the pages use.

const NUMBER = new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 });

function number(value, digits = 1) {
  return new Intl.NumberFormat(undefined, {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  }).format(value);
}

// A size in bytes, as the apps say it: "1.2 MiB", "43 MiB", "812 KiB", "0 B".
export function bytes(value) {
  const size = Number(value) || 0;
  if (size === 0) return "0 B";
  const mib = size / 1048576;
  if (mib >= 1024) {
    const gib = mib / 1024;
    const whole = Math.abs(gib - Math.round(gib)) < 0.05;
    return `${number(gib, whole ? 0 : 1)} GiB`;
  }
  // Something smaller than half a MiB is not "0 MiB".
  if (size > 0 && mib < 0.5) {
    return `${NUMBER.format(Math.max(1, Math.round(size / 1024)))} KiB`;
  }
  return `${NUMBER.format(Math.round(mib))} MiB`;
}

// A date and time, from Unix seconds: "13 December 2026 at 09:12".
export function when(seconds) {
  const value = Number(seconds);
  if (!Number.isFinite(value) || value <= 0) return "";
  const date = new Date(value * 1000);
  const day = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "long", year: "numeric" }).format(date);
  const time = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit", hour12: false }).format(date);
  return `${day} at ${time}`;
}

// How long ago, from Unix seconds: "4 minutes ago", "just now".
export function since(seconds) {
  const value = Number(seconds);
  if (!Number.isFinite(value) || value <= 0) return "";
  const delta = Math.max(0, Date.now() / 1000 - value);
  if (delta < 45) return "just now";
  const units = [
    ["day", 86400],
    ["hour", 3600],
    ["minute", 60],
  ];
  for (const [unit, size] of units) {
    if (delta >= size) {
      const count = Math.floor(delta / size);
      return `${count} ${unit}${count === 1 ? "" : "s"} ago`;
    }
  }
  return "just now";
}

// "a, b and c".
export function list(names) {
  const items = (names || []).filter((name) => name !== null && name !== undefined && name !== "").map(String);
  if (!items.length) return "";
  if (items.length === 1) return items[0];
  return `${items.slice(0, -1).join(", ")} and ${items[items.length - 1]}`;
}
