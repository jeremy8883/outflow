import {
  Badge,
  Box,
  Button,
  Checkbox,
  Group,
  Paper,
  Stack,
  Switch,
  Text,
  Title,
  Tooltip,
} from "@mantine/core";
import { notifications } from "@mantine/notifications";
import {
  Bars3Icon,
  ExclamationTriangleIcon,
  PencilSquareIcon,
  PlusIcon,
  SparklesIcon,
  TrashIcon,
} from "@heroicons/react/24/outline";
import {
  closestCenter,
  DndContext,
  type DragEndEvent,
  KeyboardSensor,
  PointerSensor,
  useSensor,
  useSensors,
} from "@dnd-kit/core";
import {
  arrayMove,
  SortableContext,
  sortableKeyboardCoordinates,
  useSortable,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import type { ReactNode } from "react";
import { useEffect, useMemo, useState } from "react";

import { useCategories } from "../../api/categories";
import {
  previewApplyRules,
  useApplyRules,
  useCreateRule,
  useDeleteRule,
  useReorderRules,
  useRules,
  useUpdateRule,
} from "../../api/rules";
import { ConfirmDeleteModal } from "../../components/ConfirmDeleteModal";
import { ErrorScreen } from "../../components/ErrorScreen";
import { LoadingScreen } from "../../components/LoadingScreen";
import { GenerateRulesModal } from "./GenerateRulesModal";
import { IconButton } from "../../components/IconButton";
import { Modal } from "../../components/Modal";
import { RuleChangesPreview } from "../../components/RuleChangesPreview";
import { RuleFormModal } from "../../components/RuleFormModal";
import { showErrorNotification } from "../../utils/notifications";
import type { Category, Rule, RuleChange, RuleFields } from "../../types";
import { summarizeNode } from "./summary";

export const RulesPage = () => {
  // No `= []` defaults: an empty array is indistinguishable from loading/errored.
  // The list — with its optimistic reorder state, which must be seeded from a
  // *present* array — lives in <RulesList>, mounted only once both reads resolve,
  // so nothing here reads a defaulted array.
  const rulesQuery = useRules();
  const categoriesQuery = useCategories();

  const createRule = useCreateRule();
  const updateRule = useUpdateRule();
  const deleteRule = useDeleteRule();

  const [formOpen, setFormOpen] = useState(false);
  const [editing, setEditing] = useState<Rule | undefined>();
  const [deleting, setDeleting] = useState<Rule | undefined>();
  const [applyOpen, setApplyOpen] = useState(false);
  const [generateOpen, setGenerateOpen] = useState(false);

  const handleSubmit = async (
    fields: RuleFields,
    applyToExisting: boolean | null,
  ) => {
    if (editing) {
      await updateRule.mutateAsync({ id: editing.id, fields, applyToExisting });
    } else {
      await createRule.mutateAsync({ fields, applyToExisting });
    }
  };

  const openNew = () => {
    setEditing(undefined);
    setFormOpen(true);
  };
  const openEdit = (rule: Rule) => {
    setEditing(rule);
    setFormOpen(true);
  };

  // isLoadingError (not isError): a failed *background* refetch keeps the cached
  // list on screen and toasts instead (see main.tsx's QueryCache.onError). Rules
  // and their category labels share one gate; only once both are present does
  // <RulesList> mount with real arrays.
  let bodyNode: ReactNode;
  if (rulesQuery.isLoadingError || categoriesQuery.isLoadingError) {
    bodyNode = (
      <ErrorScreen
        error={rulesQuery.error ?? categoriesQuery.error}
        title="Couldn't load your rules"
        onRetry={() => {
          void rulesQuery.refetch();
          void categoriesQuery.refetch();
        }}
      />
    );
  } else if (!rulesQuery.data || !categoriesQuery.data) {
    bodyNode = <LoadingScreen />;
  } else {
    bodyNode = (
      <RulesList
        rules={rulesQuery.data}
        categories={categoriesQuery.data}
        onEdit={openEdit}
        onDelete={(rule) => setDeleting(rule)}
      />
    );
  }

  return (
    <Stack>
      <Group justify="space-between">
        <div>
          <Title order={3}>Rules</Title>
          <Text size="sm" c="dimmed">
            Auto-assign a category to transactions. Rules run top to bottom; the
            first match wins. Drag to reorder.
          </Text>
        </div>
        <Group gap="xs">
          <Button
            variant="light"
            leftSection={<SparklesIcon width={16} />}
            onClick={() => setGenerateOpen(true)}
          >
            Generate with AI
          </Button>
          <Button
            variant="default"
            onClick={() => setApplyOpen(true)}
            // Disabled until rules are loaded (and non-empty) — you can't apply a
            // list we haven't got yet.
            disabled={!rulesQuery.data || rulesQuery.data.length === 0}
          >
            Apply rules now
          </Button>
          <Button leftSection={<PlusIcon width={16} />} onClick={openNew}>
            New rule
          </Button>
        </Group>
      </Group>

      {bodyNode}

      <RuleFormModal
        opened={formOpen}
        onClose={() => setFormOpen(false)}
        onSubmit={handleSubmit}
        initial={editing}
      />

      <ConfirmDeleteModal
        opened={!!deleting}
        onClose={() => setDeleting(undefined)}
        onConfirm={async () => {
          if (deleting) await deleteRule.mutateAsync(deleting.id);
        }}
        title="Delete rule?"
        message={`Delete "${deleting?.name ?? ""}"? This won't change any existing transactions.`}
      />

      <ApplyRulesModal opened={applyOpen} onClose={() => setApplyOpen(false)} />

      <GenerateRulesModal
        opened={generateOpen}
        onClose={() => setGenerateOpen(false)}
      />
    </Stack>
  );
};

/** The reorderable rule list. Split out from the page so its optimistic-order
 *  state (seeded from `rules`) only exists once the reads have resolved — the
 *  page gates on that, so this never has to defend against a defaulted-empty or
 *  undefined array. */
const RulesList = ({
  rules,
  categories,
  onEdit,
  onDelete,
}: {
  rules: Rule[];
  categories: Category[];
  onEdit: (rule: Rule) => void;
  onDelete: (rule: Rule) => void;
}) => {
  const reorderRules = useReorderRules();
  const updateRule = useUpdateRule();

  const categoryName = useMemo(
    () => new Map(categories.map((c) => [c.id, c.name])),
    [categories],
  );

  // Local copy so a reorder shows instantly (before the refetch confirms it).
  // Adopt the server list whenever it changes, *unless* it's the same id
  // sequence we already show (e.g. our own optimistic reorder echoing back).
  // Adjusting state during render (not in an effect) is the recommended way to
  // sync to a changing source without an extra render pass.
  const [order, setOrder] = useState<Rule[]>(rules);
  const [seenRules, setSeenRules] = useState(rules);
  if (seenRules !== rules) {
    setSeenRules(rules);
    const sameSequence =
      order.length === rules.length && order.every((r, i) => r.id === rules[i].id);
    if (!sameSequence) setOrder(rules);
  }

  const sensors = useSensors(
    // A small distance threshold so a plain click on the row's buttons isn't
    // swallowed as the start of a drag.
    useSensor(PointerSensor, { activationConstraint: { distance: 5 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  );

  const handleDragEnd = (event: DragEndEvent) => {
    const { active, over } = event;
    if (!over || active.id === over.id) return;
    const from = order.findIndex((r) => r.id === active.id);
    const to = order.findIndex((r) => r.id === over.id);
    if (from < 0 || to < 0) return;
    const next = arrayMove(order, from, to);
    setOrder(next);
    reorderRules.mutate(next.map((r) => r.id));
  };

  const toggleEnabled = (rule: Rule) =>
    updateRule.mutate({
      id: rule.id,
      fields: {
        name: rule.name,
        category_id: rule.category_id,
        tree: rule.tree,
        enabled: !rule.enabled,
      },
    });

  if (order.length === 0) {
    return (
      <Paper withBorder p="xl" radius="md">
        <Text c="dimmed" ta="center">
          No rules yet. Create one to auto-categorise transactions as you import
          them.
        </Text>
      </Paper>
    );
  }

  return (
    <DndContext
      sensors={sensors}
      collisionDetection={closestCenter}
      onDragEnd={handleDragEnd}
    >
      <SortableContext
        items={order.map((r) => r.id)}
        strategy={verticalListSortingStrategy}
      >
        <Stack gap="xs">
          {order.map((rule) => (
            <SortableRuleRow
              key={rule.id}
              rule={rule}
              categoryLabel={
                rule.category_id === null
                  ? null
                  : (categoryName.get(rule.category_id) ?? "Unknown")
              }
              onEdit={() => onEdit(rule)}
              onDelete={() => onDelete(rule)}
              onToggle={() => toggleEnabled(rule)}
            />
          ))}
        </Stack>
      </SortableContext>
    </DndContext>
  );
};

const SortableRuleRow = ({
  rule,
  categoryLabel,
  onEdit,
  onDelete,
  onToggle,
}: {
  rule: Rule;
  /** Resolved category name, or `null` when the rule is dormant. */
  categoryLabel: string | null;
  onEdit: () => void;
  onDelete: () => void;
  onToggle: () => void;
}) => {
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } =
    useSortable({ id: rule.id });

  return (
    <Paper
      ref={setNodeRef}
      withBorder
      p="sm"
      radius="md"
      style={{
        transform: transform
          ? `translate3d(${transform.x}px, ${transform.y}px, 0)`
          : undefined,
        transition,
        opacity: isDragging ? 0.5 : rule.enabled ? 1 : 0.55,
        zIndex: isDragging ? 2 : undefined,
        position: "relative",
      }}
    >
      <Group justify="space-between" wrap="nowrap">
        <Group gap="sm" wrap="nowrap" style={{ minWidth: 0 }}>
          <Box
            component="span"
            aria-label="Drag to reorder"
            {...attributes}
            {...listeners}
            style={{
              display: "flex",
              cursor: "grab",
              touchAction: "none",
              flexShrink: 0,
            }}
          >
            <Bars3Icon width={18} style={{ opacity: 0.5 }} />
          </Box>
          <div style={{ minWidth: 0 }}>
            <Group gap="xs">
              <Text fw={500}>{rule.name}</Text>
              {categoryLabel === null ? (
                <Badge
                  color="orange"
                  variant="light"
                  leftSection={<ExclamationTriangleIcon width={12} />}
                >
                  needs a category
                </Badge>
              ) : (
                <Badge variant="light">{categoryLabel}</Badge>
              )}
            </Group>
            <Text size="sm" c="dimmed" truncate>
              {summarizeNode(rule.tree)}
            </Text>
          </div>
        </Group>

        <Group gap="xs" wrap="nowrap">
          <Tooltip label={rule.enabled ? "Enabled" : "Disabled"}>
            <Switch
              checked={rule.enabled}
              onChange={onToggle}
              aria-label={rule.enabled ? "Disable rule" : "Enable rule"}
            />
          </Tooltip>
          <IconButton label="Edit rule" onClick={onEdit}>
            <PencilSquareIcon width={18} />
          </IconButton>
          <IconButton label="Delete rule" color="red" onClick={onDelete}>
            <TrashIcon width={18} />
          </IconButton>
        </Group>
      </Group>
    </Paper>
  );
};

const ApplyRulesModal = ({
  opened,
  onClose,
}: {
  opened: boolean;
  onClose: () => void;
}) => {
  const applyRules = useApplyRules();
  const [overwriteAll, setOverwriteAll] = useState(false);
  const [preview, setPreview] = useState<RuleChange[]>([]);
  const [loading, setLoading] = useState(false);

  // Reset the checkbox each time the modal opens.
  const [wasOpen, setWasOpen] = useState(opened);
  if (wasOpen !== opened) {
    setWasOpen(opened);
    if (opened) setOverwriteAll(false);
  }

  // Re-preview whenever the modal opens or the overwrite toggle flips.
  useEffect(() => {
    if (!opened) return;
    let cancelled = false;
    // eslint-disable-next-line react-hooks/set-state-in-effect
    setLoading(true);
    previewApplyRules(overwriteAll)
      .then((changes) => {
        if (!cancelled) setPreview(changes);
      })
      .catch(() => {
        if (!cancelled) setPreview([]);
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [opened, overwriteAll]);

  const apply = async () => {
    try {
      const count = await applyRules.mutateAsync(overwriteAll);
      notifications.show({
        color: "green",
        title: "Rules applied",
        message:
          count === 0
            ? "No transactions matched."
            : `Categorised ${count} transaction(s). Undo to revert.`,
      });
      onClose();
    } catch (e) {
      showErrorNotification(String(e), "Couldn't apply rules");
    }
  };

  return (
    <Modal
      opened={opened}
      onClose={onClose}
      title="Apply rules to existing transactions"
      size="lg"
      onAccept={() => void apply()}
    >
      <Stack>
        <Text size="sm">
          Runs every enabled rule over your existing transactions, first match
          wins. This is one undoable step.
        </Text>
        <Checkbox
          checked={overwriteAll}
          onChange={(e) => setOverwriteAll(e.currentTarget.checked)}
          label="Also re-categorise transactions that already have a category"
          description="Off by default — only uncategorised transactions are touched. App-managed categories are never changed."
        />
        <RuleChangesPreview changes={preview} loading={loading} />
        <Group justify="flex-end">
          <Button variant="default" type="button" onClick={onClose}>
            Cancel
          </Button>
          <Button
            loading={applyRules.isPending}
            disabled={loading || preview.length === 0}
            onClick={apply}
          >
            Apply to {preview.length || ""} transaction
            {preview.length === 1 ? "" : "s"}
          </Button>
        </Group>
      </Stack>
    </Modal>
  );
};
