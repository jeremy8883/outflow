import { Button, Group, Stack } from "@mantine/core";
import { zodResolver } from "@hookform/resolvers/zod";
import { useForm } from "react-hook-form";
import { z } from "zod";

import { useCategoryGroups } from "../api/categoryGroups";
import { FormProvider } from "../containers/forms/FormProvider";
import { SelectField } from "../containers/forms/SelectField";
import { TextField } from "../containers/forms/TextField";
import { showErrorNotification } from "../utils/notifications";
import type { Category, CategoryFields } from "../types";
import { Modal } from "./Modal";

const KINDS = [
  { value: "expense", label: "Expense" },
  { value: "income", label: "Income" },
  { value: "transfer", label: "Transfer" },
  { value: "loan_payment", label: "Loan payment" },
];

const schema = z.object({
  name: z.string().trim().min(1, "Name is required"),
  kind: z.string(),
  group_id: z.string().nullable(),
});

type FormValues = z.infer<typeof schema>;

type Props = {
  opened: boolean;
  onClose: () => void;
  onSubmit: (fields: CategoryFields) => Promise<void>;
  initial?: Category;
};

export const CategoryFormModal = ({
  opened,
  onClose,
  onSubmit,
  initial,
}: Props) => (
  <Modal
    opened={opened}
    onClose={onClose}
    title={initial ? "Edit category" : "New category"}
  >
    {opened && (
      <FormBody onClose={onClose} onSubmit={onSubmit} initial={initial} />
    )}
  </Modal>
);

type FormBodyProps = Omit<Props, "opened">;

const FormBody = ({ onClose, onSubmit, initial }: FormBodyProps) => {
  // No `= []` default: an empty array is indistinguishable from loading/errored,
  // which would render the Group select as "you have no groups". Read `.data`
  // only once present; while it loads (or if it fails) we gate just this one
  // field — the name/kind fields stay fully usable.
  const groupsQuery = useCategoryGroups();
  const groupOptions = groupsQuery.data
    ? groupsQuery.data.map((g) => ({
        value: String(g.id),
        label: g.name,
      }))
    : [];

  const methods = useForm<FormValues>({
    resolver: zodResolver(schema),
    defaultValues: {
      name: initial?.name ?? "",
      kind: initial?.kind ?? "expense",
      group_id:
        initial?.group_id != null ? String(initial.group_id) : null,
    },
  });

  const handleSubmit = async (values: FormValues) => {
    try {
      await onSubmit({
        name: values.name.trim(),
        kind: values.kind,
        group_id: values.group_id ? Number(values.group_id) : null,
      });
      onClose();
    } catch (e) {
      showErrorNotification(String(e), "Couldn't save category");
    }
  };

  return (
    <FormProvider {...methods} onSubmit={handleSubmit}>
      <Stack>
        <TextField<FormValues> fieldPath="name" label="Name" />
        <SelectField<FormValues>
          fieldPath="kind"
          label="Kind"
          options={KINDS}
        />
        <SelectField<FormValues>
          fieldPath="group_id"
          label="Group"
          options={groupOptions}
          placeholder={
            groupsQuery.isLoadingError
              ? "Couldn't load groups"
              : !groupsQuery.data
                ? "Loading…"
                : "No group"
          }
          disabled={!groupsQuery.data}
          clearable
          allowDeselect
        />
        <Group justify="flex-end">
          <Button variant="default" onClick={onClose} type="button">
            Cancel
          </Button>
          <Button type="submit" loading={methods.formState.isSubmitting}>
            Save
          </Button>
        </Group>
      </Stack>
    </FormProvider>
  );
};
