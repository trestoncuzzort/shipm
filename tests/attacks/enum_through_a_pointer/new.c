enum level { NONE, SOME, ALL };

int below(int v)
{
  enum level *at = (enum level *)&v;

  return *at < NONE;
}
