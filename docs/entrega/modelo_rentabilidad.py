import math
import json
FX=18.5  # MXN por USD (supuesto)
H=730
# --- AWS producción (precios mx-central-1 consultados 2026-12-08) ---
# Alta disponibilidad por etapas: hasta 24 restaurantes, endpoints en 1 zona y sin réplica
# de lectura; desde 25, endpoints en 2 zonas y réplica de Aurora (un cambio de Terraform).
ESCALON=25
prod={
 "Endpoints privados (7 servicios, 1 zona)": 7*1*0.0105*H,
 "Aurora Serverless v2 escritor (1 ACU promedio)": 1*0.126*H,
 "Almacenamiento y respaldos de Aurora (20 GB)": 20*0.105+2,
 "CloudWatch (46 alarmas) y logs": 46*0.10+3,
 "KMS (3 llaves) y Secrets Manager (2)": 3*1+2*0.40,
 "CloudFront, S3 y transferencia": 3,
}
ha_extra={
 "Endpoints en la segunda zona (7 servicios)": 7*1*0.0105*H,
 "Aurora réplica de lectura (0.5 ACU)": 0.5*0.126*H,
}
fixed_usd=sum(prod.values()); ha_usd=sum(ha_extra.values())
# variable por restaurante (10 terminales, 12 h, 30 días; ver costos.md)
d,T,h,C,P,E=30,10,12,300,150,1
Hreq=d*(C*4+P*6+T*h*60*E+50)
M=d*T*h*60*(E+2+1); Cmin=d*T*h*60
var={
 "Lambda": Hreq*(0.21/1e6+0.2*0.5*0.0000140),
 "HTTP API": Hreq*1.05/1e6,
 "WebSocket": M*1.05/1e6+Cmin*0.25/1e6,
 "DynamoDB": 0.5, "Logs": 0.5,
 "Aurora adicional (0.5 ACU por cada 25 restaurantes)": 0.5*0.126*H/25,
}
var_usd=sum(var.values())
fixed=fixed_usd*FX; ha=ha_usd*FX; varmx=var_usd*FX
def fixed_at(n): return fixed+(ha if n>=ESCALON else 0)+PAC_FIJO
def stripe(p): return (0.036*p*1.16+3)*1.16
# --- precios (MXN + IVA) ---
prices={"Esencial":699,"Pro":1499}
mix_price=(699+2*1499)/3
# Módulo de facturación CFDI: $299/mes con 100 timbres; lo contrata la mitad.
FACT=299; FACT_TIMBRES=100; TIMBRE=0.60; PAC_FIJO=299; FACT_ADOP=0.5
fact_ing=FACT_ADOP*FACT
fact_costo=FACT_ADOP*FACT_TIMBRES*TIMBRE
# Stripe cobra la suscripción y el módulo en un solo cargo
mix_stripe=(stripe(699)+2*stripe(1499))/3 + FACT_ADOP*(stripe(FACT)-3*1.16)
sup_B=250
contrib_B=mix_price+fact_ing-mix_stripe-varmx-sup_B-fact_costo
# --- paquete de implementación (una vez, por restaurante nuevo; MXN + IVA) ---
# 50 % de descuento si se contrata el plan anual (solo Esencial y la primera sucursal de Pro). Cadena se cotiza.
HORA=250; VISITA=700; DESC_ANUAL=0.5
impl_planes=[
 # plan, precio de lista, horas, visitas, qué incluye, aplica descuento anual
 ("Esencial", 3500, 5, 0, "Remoto: configuración, carga del menú, usuarios y una capacitación en videollamada", True),
 ("Pro (primera sucursal)", 6500, 7.5, 1, "Lo de Esencial, dos capacitaciones y una visita para acompañar el primer servicio", True),
 ("Pro (cada sucursal adicional)", 2500, 3, 1, "Configuración de la sucursal, su menú y su personal, con una visita", False),
]
def impl_row(p,precio,h,v,inc,desc):
    costo=h*HORA+v*VISITA
    util=lambda x: x-costo-stripe(x)
    return dict(plan=p,precio=precio,incluye=inc,horas=h,visitas=v,costo=round(costo),
                util=round(util(precio)),precio_anual=round(precio*(1-DESC_ANUAL*desc)),util_anual=round(util(precio*(1-DESC_ANUAL*desc))))
impl=[impl_row(*x) for x in impl_planes]
impl_esencial=impl[0]["precio"]; impl_pro=impl[1]["precio"]
# --- modelo anterior (A) ---
licencia=18000; poliza=900; visita=700
rev_A=poliza+licencia/36
emerg=visita/3
cost_A=visita+emerg
contrib_A=rev_A-cost_A
hw=(14000+2500+1000)/36; luz=150
rest_A=poliza+licencia/36+hw+luz
def util_B(n): return contrib_B*n-fixed_at(n)
def first(cond):
    x=0.0
    while not cond(x): x+=0.01
    return x
be_B=first(lambda n: util_B(n)>=0)
cross=first(lambda n: util_B(n)>=contrib_A*n)
cross_sin_emerg=first(lambda n: util_B(n)>=(rev_A-visita)*n)
rows=[]
for n in (6,12,25,35,50):
    rows.append(dict(n=n,A=contrib_A*n,B=util_B(n),aws_por_rest=(fixed+(ha if n>=ESCALON else 0)+varmx*n)/n))
out=dict(FX=FX,prod={k:round(v,2) for k,v in prod.items()},ha_extra={k:round(v,2) for k,v in ha_extra.items()},
 fixed_usd=round(fixed_usd,2),fixed_mxn=round(fixed),ha_usd=round(ha_usd,2),ha_mxn=round(ha),escalon=ESCALON,
 var={k:round(v,2) for k,v in var.items()},var_usd=round(var_usd,2),var_mxn=round(varmx),Hreq=Hreq,M=M,Cmin=Cmin,
 stripe={k:round(stripe(v),1) for k,v in prices.items()},mix_price=round(mix_price,2),mix_stripe=round(mix_stripe,1),
 fact=FACT,fact_timbres=FACT_TIMBRES,timbre=TIMBRE,pac_fijo=PAC_FIJO,fact_adop=FACT_ADOP,fact_ing=round(fact_ing),fact_costo=round(fact_costo),
 impl=impl,impl_esencial=impl_esencial,impl_pro=impl_pro,desc_anual=DESC_ANUAL,
 contrib_B=round(contrib_B),rev_A=round(rev_A),contrib_A=round(contrib_A),hw=round(hw),rest_A=round(rest_A),
 be_B=round(be_B,2),cross=round(cross,2),cost_A=round(cost_A),cross_sin_emerg=round(cross_sin_emerg,2),rows=[{k:round(v) for k,v in r.items()} for r in rows])
json.dump(out,open("model.json","w"),ensure_ascii=False,indent=1); print(json.dumps(out,ensure_ascii=False,indent=1))
# --- gráfica SVG ---
W,Hh=1200,680; L,R,Tp,B=120,190,90,90
xs=range(0,61); xmax=60
ya=[contrib_A*n for n in xs]; yb=[util_B(n) for n in xs]
ymin=-6000; ymax=60000
X=lambda n:L+(W-L-R)*n/xmax
Y=lambda v:Tp+(Hh-Tp-B)*(1-(v-ymin)/(ymax-ymin))
s=[f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{Hh}" font-family="DejaVu Sans, sans-serif">',
 f'<rect width="{W}" height="{Hh}" fill="#ffffff"/>',
 f'<text x="{L}" y="40" font-size="26" font-weight="bold" fill="#191919">Utilidad mensual del proveedor según número de restaurantes</text>',
 f'<text x="{L}" y="70" font-size="18" fill="#666666">MXN al mes, antes de sueldos. Cifras supuestas (ver tabla de supuestos).</text>']
for v in range(0,60001,10000):
    s.append(f'<line x1="{L}" x2="{W-R}" y1="{Y(v)}" y2="{Y(v)}" stroke="#e6e6e6" stroke-width="1"/>')
    s.append(f'<text x="{L-12}" y="{Y(v)+6}" font-size="17" text-anchor="end" fill="#666666">${v:,.0f}</text>')
s.append(f'<line x1="{L}" x2="{W-R}" y1="{Y(0)}" y2="{Y(0)}" stroke="#999999" stroke-width="1.5"/>')
for n in range(0,61,10):
    s.append(f'<text x="{X(n)}" y="{Hh-B+30}" font-size="17" text-anchor="middle" fill="#666666">{n}</text>')
s.append(f'<text x="{(L+W-R)/2}" y="{Hh-25}" font-size="18" text-anchor="middle" fill="#666666">Restaurantes clientes</text>')
def path(ys): return "M"+" L".join(f"{X(n):.1f},{Y(v):.1f}" for n,v in zip(xs,ys))
s.append(f'<path d="{path(ya)}" fill="none" stroke="#f47230" stroke-width="3"/>')
s.append(f'<path d="{path(yb)}" fill="none" stroke="#257de0" stroke-width="3"/>')
s.append(f'<text x="{X(60)+10}" y="{Y(ya[-1])+6}" font-size="18" fill="#191919">A. Instalado en</text><text x="{X(60)+10}" y="{Y(ya[-1])+28}" font-size="18" fill="#191919">cada local</text>')
s.append(f'<text x="{X(60)+10}" y="{Y(yb[-1])+6}" font-size="18" font-weight="bold" fill="#191919">B. SaaS en AWS</text>')
for n,lab,dy in ((be_B,f"Equilibrio SaaS: {be_B:.0f} restaurantes",-18),(cross,f"El SaaS supera al modelo actual: {cross:.0f}",-18)):
    v=util_B(n)
    s.append(f'<circle cx="{X(n)}" cy="{Y(v)}" r="7" fill="#257de0" stroke="#ffffff" stroke-width="2"/>')
for n,lab in ((12,"Hoy: 12 clientes"),):
    s.append(f'<line x1="{X(n)}" x2="{X(n)}" y1="{Tp}" y2="{Hh-B}" stroke="#999999" stroke-dasharray="5,5"/>')
    s.append(f'<text x="{X(n)+8}" y="{Tp+20}" font-size="17" fill="#666666">{lab}</text>')
v=util_B(be_B)
s.append(f'<text x="{X(be_B)+12}" y="{Y(v)+28}" font-size="17" fill="#191919">Equilibrio del SaaS: {math.ceil(be_B)} restaurantes</text>')
v=util_B(cross)
s.append(f'<text x="{X(cross)-14}" y="{Y(v)-18}" font-size="17" text-anchor="end" fill="#191919">El SaaS supera</text>')
s.append(f'<text x="{X(cross)-14}" y="{Y(v)+2}" font-size="17" text-anchor="end" fill="#191919">al actual desde {math.ceil(cross)}</text>')
v=util_B(ESCALON)
s.append(f'<text x="{X(ESCALON)-14}" y="{Y(v)-22}" font-size="17" text-anchor="end" fill="#666666">Desde {ESCALON}: alta disponibilidad completa</text>')
s.append('</svg>')
open("rentabilidad.svg","w").write("\n".join(s))
