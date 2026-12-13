import { useEffect } from "react";
import { Anchor, Button, Group, Stack } from "@mantine/core";
import { zodResolver } from "@hookform/resolvers/zod";
import { useForm, useWatch } from "react-hook-form";
import { z } from "zod";

import { useDefaultCurrency } from "../api/settings";
import { FormProvider } from "../containers/forms/FormProvider";
import { SelectField } from "../containers/forms/SelectField";
import { TextField } from "../containers/forms/TextField";
import { ACCOUNT_KIND_OPTIONS } from "../utils/accounts";
import {
  CRYPTO_CURRENCIES,
  DEFAULT_CURRENCY,
  FIAT_CURRENCIES,
  isCryptoCurrency,
} from "../utils/money";
import { showErrorNotification } from "../utils/notifications";
import type { Account, AccountFields } from "../types";
import { Modal } from "./Modal";

// blockchain.com's explorer covers only some of our curated coins; the link
// renders only for these.
const EXPLORER_PATHS: Record<string, string> = { BTC: "btc", ETH: "eth" };

const schema = z.object({
  name: z.string().trim().min(1, "Name is required"),
  kind: z.string(),
  currency: z.string(),
  wallet_address: z.string(),
});

type FormValues = z.infer<typeof schema>;

type Props = {
  opened: boolean;
  onClose: () => void;
  onSubmit: (fields: AccountFields) => Promise<void>;
  initial?: Account;
};

export const AccountFormModal = ({
  opened,
  onClose,
  onSubmit,
  initial,
}: Props) => (
  <Modal
    opened={opened}
    onClose={onClose}
    title={initial ? "Edit account" : "New account"}
  >
    {opened && (
      <FormBody onClose={onClose} onSubmit={onSubmit} initial={initial} />
    )}
  </Modal>
);

type FormBodyProps = Omit<Props, "opened">;

const FormBody = ({ onClose, onSubmit, initial }: FormBodyProps) => {
  // The app-wide default currency (a setting). Usually cached by the time the
  // modal opens; falls back to the constant while it loads.
  const defaultCurrency = useDefaultCurrency().data ?? DEFAULT_CURRENCY;
  const methods = useForm<FormValues>({
    resolver: zodResolver(schema),
    defaultValues: {
      name: initial?.name ?? "",
      kind: initial?.kind ?? "checking",
      currency: initial?.currency ?? defaultCurrency,
      wallet_address: initial?.wallet_address ?? "",
    },
  });

  // Crypto accounts pick from the curated ticker list, everything else from the
  // fiat list. When the kind flips across that boundary the current currency no
  // longer fits, so it snaps to the new list's default. (No-op when it already
  // fits — editing a crypto account doesn't clobber its currency.)
  // (useWatch, not methods.watch: the React Compiler can't memoise around
  // watch(), and skips the whole component.)
  const [kind, watchedCoin, rawAddress] = useWatch({
    control: methods.control,
    name: ["kind", "currency", "wallet_address"],
  });
  const isCrypto = kind === "crypto";
  // Live link to the wallet on a public explorer — tracks the fields as the
  // user edits, so it works before saving too.
  const watchedAddress = (rawAddress ?? "").trim();
  const explorerPath = EXPLORER_PATHS[watchedCoin];
  const explorerUrl =
    isCrypto && explorerPath && watchedAddress
      ? `https://www.blockchain.com/explorer/addresses/${explorerPath}/${encodeURIComponent(watchedAddress)}`
      : null;
  useEffect(() => {
    const currency = methods.getValues("currency");
    if (isCrypto && !isCryptoCurrency(currency)) {
      methods.setValue("currency", "BTC");
    } else if (!isCrypto && isCryptoCurrency(currency)) {
      methods.setValue("currency", defaultCurrency);
    }
  }, [isCrypto, defaultCurrency, methods]);

  const handleSubmit = async (values: FormValues) => {
    try {
      await onSubmit({
        ...values,
        name: values.name.trim(),
        wallet_address:
          values.kind === "crypto"
            ? values.wallet_address.trim() || null
            : null,
      });
      onClose();
    } catch (e) {
      showErrorNotification(String(e), "Couldn't save account");
    }
  };

  return (
    <FormProvider {...methods} onSubmit={handleSubmit}>
      <Stack>
        <TextField<FormValues> fieldPath="name" label="Name" />
        <SelectField<FormValues>
          fieldPath="kind"
          label="Kind"
          options={ACCOUNT_KIND_OPTIONS}
        />
        <SelectField<FormValues>
          fieldPath="currency"
          label={isCrypto ? "Coin" : "Currency"}
          options={isCrypto ? CRYPTO_CURRENCIES : FIAT_CURRENCIES}
          searchable
        />
        {isCrypto && (
          <Stack gap={4}>
            <TextField<FormValues>
              fieldPath="wallet_address"
              label="Wallet address (public)"
              description="BTC transactions can be synced from the chain; other coins still come in via CSV import."
            />
            {explorerUrl && (
              <Anchor
                size="xs"
                href={explorerUrl}
                target="_blank"
                rel="noreferrer"
              >
                View wallet on blockchain.com
              </Anchor>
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
