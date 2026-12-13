import {
  Button,
  Group,
  NumberInput,
  Paper,
  SegmentedControl,
  Select,
  Stack,
  TextInput,
} from "@mantine/core";
import { PlusIcon, TrashIcon } from "@heroicons/react/24/outline";

import { IconButton } from "../../components/IconButton";
import type { CompareOp, RuleNode, TargetField } from "../../types";
import { centsToDollars, dollarsToCents } from "../../utils/money";
import {
  FIELD_LABELS,
  isNumericField,
  newComparison,
  newGroup,
  OP_LABELS,
  opsForField,
  TARGET_FIELDS,
} from "./summary";

type Props = {
  node: RuleNode;
  onChange: (next: RuleNode) => void;
  /** Absent for the root group, which can't be removed. */
  onRemove?: () => void;
  depth?: number;
};

const fieldOptions = TARGET_FIELDS.map((f) => ({
  value: f,
  label: FIELD_LABELS[f],
}));

const opOptions = (field: TargetField) =>
  opsForField(field).map((op) => ({ value: op, label: OP_LABELS[op] }));

/** When the field's type changes, snap the operator to a valid one and clear the
 *  value (text vs. cents aren't interchangeable). */
const retargetField = (node: Extract<RuleNode, { type: "comparison" }>, field: TargetField): RuleNode => {
  const ops = opsForField(field);
  const op = ops.includes(node.op) ? node.op : ops[0];
  const sameKind = isNumericField(field) === isNumericField(node.field);
  return { type: "comparison", field, op, value: sameKind ? node.value : "" };
};

const ComparisonEditor = ({
  node,
  onChange,
  onRemove,
}: {
  node: Extract<RuleNode, { type: "comparison" }>;
  onChange: (next: RuleNode) => void;
  onRemove: () => void;
}) => {
  const numeric = isNumericField(node.field);
  const dollars = node.value === "" ? "" : centsToDollars(Number(node.value));

  return (
    <Group gap="xs" wrap="nowrap" align="flex-start">
      <Select
        aria-label="Field"
        w={150}
        data={fieldOptions}
        value={node.field}
        allowDeselect={false}
        comboboxProps={{ withinPortal: true }}
        onChange={(v) =>
          v && onChange(retargetField(node, v as TargetField))
        }
      />
      <Select
        aria-label="Operator"
        w={130}
        data={opOptions(node.field)}
        value={node.op}
        allowDeselect={false}
        comboboxProps={{ withinPortal: true }}
        onChange={(v) => v && onChange({ ...node, op: v as CompareOp })}
      />
      {numeric ? (
        <NumberInput
          aria-label="Amount"
          w={140}
          prefix="$"
          decimalScale={2}
          fixedDecimalScale
          min={0}
          hideControls
          value={dollars}
          onChange={(v) =>
            onChange({
              ...node,
              value: v === "" ? "" : String(dollarsToCents(Number(v))),
            })
          }
        />
      ) : (
        <TextInput
          aria-label="Text"
          style={{ flex: 1 }}
          placeholder="e.g. BP CONNECT"
          value={node.value}
          onChange={(e) => onChange({ ...node, value: e.currentTarget.value })}
        />
      )}
      <IconButton
        label="Remove condition"
        color="red"
        onClick={onRemove}
        mt={4}
      >
        <TrashIcon width={16} />
      </IconButton>
    </Group>
  );
};

export const RuleTreeEditor = ({ node, onChange, onRemove, depth = 0 }: Props) => {
  if (node.type === "comparison") {
    return (
      <ComparisonEditor
        node={node}
        onChange={onChange}
        onRemove={onRemove ?? (() => {})}
      />
    );
  }

  const setChild = (index: number, next: RuleNode) =>
    onChange({
      ...node,
      children: node.children.map((c, i) => (i === index ? next : c)),
    });

  const removeChild = (index: number) =>
    onChange({
      ...node,
      children: node.children.filter((_, i) => i !== index),
    });

  const addChild = (child: RuleNode) =>
    onChange({ ...node, children: [...node.children, child] });

  return (
    <Paper
      withBorder
      p="sm"
      radius="md"
      // Subtle alternating shade for nested groups, resolved per colour scheme
      // (the previous hard-coded gray-0 was invisible/blinding in dark mode).
      bg={
        depth % 2 === 0
          ? undefined
          : "light-dark(var(--mantine-color-gray-0), var(--mantine-color-dark-6))"
      }
    >
      <Stack gap="xs">
        <Group justify="space-between">
          <SegmentedControl
            size="xs"
            data={[
              { value: "and", label: "Match all (AND)" },
              { value: "or", label: "Match any (OR)" },
            ]}
            value={node.operator}
            onChange={(v) => onChange({ ...node, operator: v as "and" | "or" })}
          />
          {onRemove && (
            <IconButton label="Remove group" color="red" onClick={onRemove}>
              <TrashIcon width={16} />
            </IconButton>
          )}
        </Group>

        {node.children.length === 0 && (
          <Group c="dimmed" fz="sm" pl={4}>
            No conditions yet — add one below.
          </Group>
        )}

        <Stack gap="xs" pl={depth > 0 ? "sm" : 0}>
          {node.children.map((child, i) => (
            <RuleTreeEditor
              key={i}
              node={child}
              depth={depth + 1}
              onChange={(next) => setChild(i, next)}
              onRemove={() => removeChild(i)}
            />
          ))}
        </Stack>

        <Group gap="xs">
          <Button
            type="button"
            size="xs"
            variant="light"
            leftSection={<PlusIcon width={14} />}
            onClick={() => addChild(newComparison())}
          >
            Condition
          </Button>
          <Button
            type="button"
            size="xs"
            variant="subtle"
            leftSection={<PlusIcon width={14} />}
            onClick={() => addChild(newGroup())}
          >
            Group
          </Button>
        </Group>
      </Stack>
    </Paper>
  );
};
