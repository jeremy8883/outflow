import { Center, Loader } from "@mantine/core";

/** The standard "a read is still in flight and we have nothing to show yet"
 *  state. Use it on a *cold* load (no cached data); once data exists, a
 *  background refetch is signalled by the global top bar instead, not by
 *  swapping the content out for this. Sized to match ErrorScreen so the two
 *  don't jump the layout as a query resolves. */
export const LoadingScreen = () => (
  <Center mih={300}>
    <Loader />
  </Center>
);
