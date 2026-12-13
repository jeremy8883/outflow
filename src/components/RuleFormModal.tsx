import {
  Alert,
  Button,
  Checkbox,
  Divider,
  Group,
  Stack,
  Text,
} from "@mantine/core";
import { zodResolver } from "@hookform/resolvers/zod";
import { useEffect, useState } from "react";
import { useController, useForm } from "react-hook-form";
import { z } from "zod";

import { previewRuleChanges } from "../api/rules";
import { CheckBoxField } from "../containers/forms/CheckBoxField";
import { FormProvider } from "../containers/forms/FormProvider";
import { TextField } from "../containers/forms/TextField";
import { RuleTreeEditor } from "../pages/Rules/RuleTreeEditor";
import { emptyTree, validateTree } from "../pages/Rules/summary";
import { showErrorNotification } from "../utils/notifications";
import type { Rule, RuleChange, RuleFields, RuleNode } from "../types";
import { CategorySelect } from "./CategorySelect";
import { Modal } from "./Modal";
import { RuleChangesPreview } from "./RuleChangesPreview";

const schema = z.object({
  name: z.string().trim().min(1, "Name is required"),
  category_id: z.string({ message: "Pick a category" }).min(1, "Pick a category"),
  enabled: z.boolean(),
});

type FormValues = z.infer<typeof schema>;

type Props = {
  opened: boolean;
  onClose: () => void;
  onSubmit: (
    fields: RuleFields,
    applyToExisting: boolean | null,
  ) => Promise<void>;
  /** An existing rule to edit. Present ⇒ the modal is in "edit" mode. */
  initial?: Rule;
  /** Pre-filled values for a *new* rule (e.g. seeded from a transaction). Used
   *  only when `initial` is absent; the modal still creates rather than edits. */
  seed?: Partial<RuleFields>;
};

export const RuleFormModal = ({
  opened,
  onClose,
  onSubmit,
  initial,
  seed,
}: Props) => (
  <Modal
    opened={opened}
    onClose={onClose}
    title={initial ? "Edit rule" : "New rule"}
  >
    {opened && (
      <FormBody
        onClose={onClose}
        onSubmit={onSubmit}
        initial={initial}
        seed={seed}
      />
    )}
  </Modal>
);

type FormBodyProps = Omit<Props, "opened">;

const FormBody = ({ onClose, onSubmit, initial, seed }: FormBodyProps) => {
  // The condition tree is recursive/arbitrary-depth, which react-hook-form's
  // field arrays model poorly, so it lives in local state and is merged in on
  // submit. The scalar fields stay on react-hook-form.
  const [tree, setTree] = useState<RuleNode>(
    initial?.tree ?? seed?.tree ?? emptyTree(),
  );
  const [treeError, setTreeError] = useState<string | null>(null);

  // "Apply to existing on save" + its preview.
  const [applyOnSave, setApplyOnSave] = useState(false);
  const [overwriteAll, setOverwriteAll] = useState(false);
  const [preview, setPreview] = useState<RuleChange[]>([]);
  const [previewLoading, setPreviewLoading] = useState(false);

  const methods = useForm<FormValues>({
    resolver: zodResolver(schema),
    defaultValues: {
      name: initial?.name ?? seed?.name ?? "",
      category_id:
        initial?.category_id != null
          ? String(initial.category_id)
          : seed?.category_id != null
            ? String(seed.category_id)
            : "",
      enabled: initial?.enabled ?? seed?.enabled ?? true,
    },
  });

  const { field: category } = useController({
    control: methods.control,
    name: "category_id",
  });
  const categoryError = methods.formState.errors.category_id?.message;

  // The fields needed to preview the (possibly unsaved) rule. Name/enabled don't
  // affect what a rule matches, so the preview only depends on category + tree.
  const previewReady =
    applyOnSave && !!category.value && validateTree(tree) === null;

  useEffect(() => {
    if (!previewReady) {
      // eslint-disable-next-line react-hooks/set-state-in-effect
      setPreview([]);
      return;
    }
    let cancelled = false;
    setPreviewLoading(true);
    const fields: RuleFields = {
      name: "preview",
      category_id: Number(category.value),
      tree,
      enabled: true,
    };
    // Debounce so each keystroke in the tree editor doesn't fire a query.
    const handle = setTimeout(() => {
      previewRuleChanges(fields, overwriteAll)
        .then((changes) => {
          if (!cancelled) setPreview(changes);
        })
        .catch(() => {
          if (!cancelled) setPreview([]);
        })
        .finally(() => {
          if (!cancelled) setPreviewLoading(false);
        });
    }, 300);
    return () => {
      cancelled = true;
      clearTimeout(handle);
    };
  }, [previewReady, category.value, tree, overwriteAll]);

  const handleSubmit = async (values: FormValues) => {
    const err = validateTree(tree);
    if (err) {
      setTreeError(err);
      return;
    }
    setTreeError(null);
    try {
      await onSubmit(
        {
          name: values.name.trim(),
          category_id: Number(values.category_id),
          tree,
          enabled: values.enabled,
        },
        applyOnSave ? overwriteAll : null,
      );
      onClose();
    } catch (e) {
      showErrorNotification(String(e), "Couldn't save rule");
    }
  };

  return (
    <FormProvider {...methods} onSubmit={handleSubmit}>
      <Stack>
        {/* No autoFocus: the shared Modal owns first-field focus (desktop
            only) — see components/Modal. */}
        <TextField<FormValues> fieldPath="name" label="Name" />
        <CheckBoxField<FormValues> fieldPath="enabled" label="Enabled" />

        <Divider label="When a transaction matches…" labelPosition="left" />
        <Text size="xs" c="dimmed">
          The first rule whose conditions match wins. Outflow/Inflow compare the
          spend/deposit amount; an outflow condition never matches income.
        </Text>
        <RuleTreeEditor node={tree} onChange={setTree} />
        {treeError && (
          <Alert color="red" variant="light">
            {treeError}
          </Alert>
        )}

        <Divider label="…assign this category" labelPosition="left" />
        <CategorySelect
          value={category.value || null}
          onChange={(v) => category.onChange(v ?? "")}
          placeholder="Pick or create a category"
          error={categoryError}
        />

        <Divider label="Apply to existing transactions" labelPosition="left" />
        <Checkbox
          checked={applyOnSave}
          onChange={(e) => setApplyOnSave(e.currentTarget.checked)}
          label="Run this rule over existing transactions on save"
        />
        {applyOnSave && (
          <Stack gap="xs" pl="md">
            <Checkbox
              checked={overwriteAll}
              onChange={(e) => setOverwriteAll(e.currentTarget.checked)}
              label="Also re-categorise transactions that already have a category"
            />
            {category.value && validateTree(tree) !== null ? (
              <Text size="sm" c="dimmed">
                Finish the conditions above to preview the changes.
              </Text>
            ) : !category.value ? (
              <Text size="sm" c="dimmed">
                Pick a category above to preview the changes.
              </Text>
            ) : (
              <RuleChangesPreview changes={preview} loading={previewLoading} />
            )}
          </Stack>
        )}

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
