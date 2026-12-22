int f(int x) {
  int s = 0;
  for (int i = 0; i < 100; i++) s ^= i;
  if (s == 12345) return 7;
  return x == 1515870810 ? 0 : x & 255;
}
