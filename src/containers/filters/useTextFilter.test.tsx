import { MantineProvider } from "@mantine/core";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, useLocation } from "react-router";
import { describe, expect, it } from "vitest";

import { useTextFilter } from "./useTextFilter";

const Harness = () => {
  const [, node] = useTextFilter({ label: "Search", qsKey: "q", debounceMs: 30 });
  const loc = useLocation();
  return (
    <>
      <div data-testid="search">{loc.search}</div>
      {node}
    </>
  );
};

const renderAt = (entry: string) =>
  render(
    <MantineProvider>
      <MemoryRouter initialEntries={[entry]}>
        <Harness />
      </MemoryRouter>
    </MantineProvider>,
  );

describe("useTextFilter", () => {
  it("hydrates the input from the query param", () => {
    renderAt("/x?q=hello");
    expect(screen.getByLabelText<HTMLInputElement>("Search").value).toBe("hello");
  });

  it("writes the typed value to the URL after the debounce settles", async () => {
    renderAt("/x");
    fireEvent.change(screen.getByLabelText("Search"), {
      target: { value: "coffee" },
    });
    await waitFor(() =>
      expect(screen.getByTestId("search").textContent).toBe("?q=coffee"),
    );
  });

  it("removes the param when the input is cleared", async () => {
    renderAt("/x?q=coffee");
    fireEvent.change(screen.getByLabelText("Search"), { target: { value: "" } });
    await waitFor(() =>
      expect(screen.getByTestId("search").textContent).toBe(""),
    );
  });
});
