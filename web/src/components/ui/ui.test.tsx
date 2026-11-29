import { render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it } from "vitest";
import { cn } from "@/lib/format";
import { Badge, Button, ButtonLink, IconButton, buttonClasses } from "./index";

describe("ui kit (shadcn-based)", () => {
  it("cn merges conflicting tailwind classes, later wins", () => {
    expect(cn("h-8 px-3 text-sm", false, "h-7 text-xs")).toBe("px-3 h-7 text-xs");
    expect(cn("text-xs text-fg-muted", "text-sev-critical")).toBe("text-xs text-sev-critical");
  });

  it("Button keeps the MANTIS variant/size API", () => {
    render(
      <Button variant="primary" size="sm" loading>
        Run
      </Button>,
    );
    const b = screen.getByRole("button", { name: "Run" });
    expect(b).toHaveProperty("disabled", true);
    expect(b.getAttribute("type")).toBe("button");
    expect(b.className).toContain("bg-accent");
    expect(b.className).toContain("h-7");
    expect(b.querySelector("svg.animate-spin")).not.toBeNull();
    expect(buttonClasses("danger", "md")).toContain("text-sev-critical");
  });

  it("ButtonLink renders a router link with button styling", () => {
    render(
      <MemoryRouter future={{ v7_startTransition: true, v7_relativeSplatPath: true }}>
        <ButtonLink to="/repos" variant="secondary">
          Repos
        </ButtonLink>
      </MemoryRouter>,
    );
    const a = screen.getByRole("link", { name: "Repos" });
    expect(a.getAttribute("href")).toBe("/repos");
    expect(a.getAttribute("type")).toBeNull();
    expect(a.className).toContain("border-border");
  });

  it("IconButton is compact and labelled", () => {
    render(<IconButton label="Close" size="sm">x</IconButton>);
    const b = screen.getByRole("button", { name: "Close" });
    expect(b.className).toContain("h-7");
    expect(b.className).toContain("w-8");
    expect(b.className).not.toContain("px-2");
  });

  it("Badge maps tones", () => {
    render(<Badge tone="critical" mono>SQLi</Badge>);
    const el = screen.getByText("SQLi");
    expect(el.className).toContain("text-sev-critical");
    expect(el.className).toContain("font-mono");
  });
});
