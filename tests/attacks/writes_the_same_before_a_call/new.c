void run(void);

void step(int *state, int n)
{
  state[0] = 3 - (n & 1);
  run();
  state[0] = 0;
}
