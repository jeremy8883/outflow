import { fireEvent, render } from "@testing-library/react";
import { MantineProvider } from "@mantine/core";
import { FormProvider, useForm } from "react-hook-form";
import { describe, expect, it, vi } from "vitest";

import { DateField } from "./index";

type Values = { date: string };

const Harness = ({ onBlur }: { onBlur: () => void }) => {
  const methods = useForm<Values>({ defaultValues: { date: "2026-06-09" } });
  return (
    <MantineProvider>
      <FormProvider {...methods}>
        <DateField<Values> fieldPath="date" onBlur={onBlur} />
      </FormProvider>
    </MantineProvider>
  );
};

describe("DateField", () => {
  // Regression: the field used to drop the caller's onBlur, so the grid's
  // save-on-blur never fired and editing a date didn't persist.
  it("forwards onBlur to the caller", () => {
    const onBlur = vi.fn();
    const { container } = render(<Harness onBlur={onBlur} />);
    // The visible date input (Mantine puts the name on a separate hidden input).
    const input = container.querySelector(
      "input[data-dates-input]",
    ) as HTMLInputElement;
    fireEvent.focus(input);
    fireEvent.blur(input);
    expect(onBlur).toHaveBeenCalledTimes(1);
  });
});
