enum level { LOW, HIGH = 5 };

enum level raise(unsigned by)
{
  return (enum level)by;
}
