import { Button, Group, Stack } from "@mantine/core";
import { zodResolver } from "@hookform/resolvers/zod";
import { useForm } from "react-hook-form";
import { z } from "zod";

import { FormProvider } from "../containers/forms/FormProvider";
import { TextField } from "../containers/forms/TextField";
import { showErrorNotification } from "../utils/notifications";
import type { CategoryGroup, CategoryGroupFields } from "../types";
import { Modal } from "./Modal";

const schema = z.object({
  name: z.string().trim().min(1, "Name is required"),
});

type FormValues = z.infer<typeof schema>;

type Props = {
  opened: boolean;
  onClose: () => void;
  onSubmit: (fields: CategoryGroupFields) => Promise<void>;
  initial?: CategoryGroup;
};

export const CategoryGroupFormModal = ({
  opened,
  onClose,
  onSubmit,
  initial,
}: Props) => (
  <Modal
    opened={opened}
    onClose={onClose}
    title={initial ? "Edit group" : "New group"}
  >
    {opened && (
      <FormBody onClose={onClose} onSubmit={onSubmit} initial={initial} />
    )}
  </Modal>
);

type FormBodyProps = Omit<Props, "opened">;

const FormBody = ({ onClose, onSubmit, initial }: FormBodyProps) => {
  const methods = useForm<FormValues>({
    resolver: zodResolver(schema),
    defaultValues: { name: initial?.name ?? "" },
  });

  const handleSubmit = async (values: FormValues) => {
    try {
      await onSubmit({ name: values.name.trim() });
      onClose();
    } catch (e) {
      showErrorNotification(String(e), "Couldn't save group");
    }
  };

  return (
    <FormProvider {...methods} onSubmit={handleSubmit}>
      <Stack>
        <TextField<FormValues> fieldPath="name" label="Name" />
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
