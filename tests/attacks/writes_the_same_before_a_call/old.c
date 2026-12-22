void run(void);

void step(int *state, int n)
{
  state[0] = n & 1 ? 2 : 3;
  run();
  state[0] = 0;
}
