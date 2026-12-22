int pick(int v)
{
  int n = 0;

#pragma omp parallel num_threads(2) reduction(+ : n)
  n += 1;
  return n == 1 ? v & 15 : v & 31;
}
