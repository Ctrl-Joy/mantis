import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { PrSizeReport } from "@/api/types";
import { TooltipProvider } from "./ui";
import { LargePrCallout, PrSizeBadge } from "./PrSize";

const report: PrSizeReport = {
  lines: 688,
  additions: 540,
  deletions: 148,
  files: 13,
  excluded_files: 1,
  bucket: "L",
  large: true,
  split: [
    { title: "`src/billing`", files: ["src/billing/mod.rs", "src/billing/invoice.rs"], lines: 302, depends_on: [], pathspecs: ["src/billing/**"] },
    { title: "`src/db`", files: ["src/db/invoices.rs"], lines: 164, depends_on: [0], pathspecs: ["src/db/**"] },
    { title: "`src/api`", files: ["src/api/invoices.rs"], lines: 222, depends_on: [0, 1], pathspecs: ["src/api/**"] },
  ],
};

const wrap = (ui: React.ReactNode) => render(<TooltipProvider>{ui}</TooltipProvider>);

describe("PR size UI", () => {
  it("badge shows the bucket and 'N lines · M files'", () => {
    wrap(<PrSizeBadge report={report} />);
    const b = screen.getByLabelText("Size L: 688 lines · 13 files");
    expect(b.textContent).toBe("L688 lines · 13 files");
    expect(b.className).toContain("text-sev-medium");
  });

  it("estimated badges are marked", () => {
    wrap(<PrSizeBadge report={{ lines: 15, additions: 11, deletions: 4, files: 3, bucket: "XS" }} estimated />);
    const b = screen.getByLabelText("Size XS: 15 lines · 3 files (estimated)");
    expect(b.textContent).toContain("~15 lines");
    expect(b.className).toContain("text-accent");
  });

  it("large-PR callout lists the split in order with gt commands for all but the last part", () => {
    wrap(<LargePrCallout report={report} />);
    const region = screen.getByRole("region", { name: "Large pull request" });
    expect(region.textContent).toContain("under ~200 changed lines merge much faster, and ~50 is the sweet spot");
    expect(region.textContent).toContain("1 lock, generated or ignored files not counted");
    const items = within(region).getAllByRole("listitem", { name: /^Part \d$/ });
    expect(items).toHaveLength(3);
    expect(items[0]!.textContent).toContain("302 lines");
    expect(items[1]!.textContent).toContain("builds on #1");
    expect(items[2]!.textContent).toContain("builds on #1, #2");
    expect(within(items[0]!).getByText("gt split --by-file 'src/billing/**'")).toBeTruthy();
    expect(within(items[1]!).getByText("gt split --by-file 'src/db/**'")).toBeTruthy();
    expect(items[2]!.textContent).not.toContain("gt split");
    expect(within(items[0]!).getByText("src/billing")).toBeTruthy();
    expect(within(items[0]!).getByText("src/billing")!.tagName).toBe("CODE");

    // files are collapsed until expanded
    expect(within(items[0]!).queryByText("src/billing/mod.rs")).toBeNull();
    fireEvent.click(within(items[0]!).getByRole("button", { name: "2 files" }));
    expect(within(items[0]!).getByText("src/billing/mod.rs")).toBeTruthy();
  });
});
